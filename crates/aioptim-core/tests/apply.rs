//! Applying a fix and undoing it, on a fake home: what is shown, what is written, and when it is
//! refused.

mod common;

use std::fs;

use aioptim_core::{Aioptim, DiffLine, Error, FileChange, Finding, LaterEdits, RuleId};
use common::rollout::Rollout;
use common::{last_30_days, now, Machine};

const LINE: &str = "`src/app.rs`: search it for the part you need, then read only those lines.";

/// Sessions that read one file again and again, which a line in the agent file fixes.
fn re_reading() -> Machine {
    let m = Machine::new();
    m.twice(|t| {
        for _ in 0..3 {
            t.read("src/app.rs", 5000);
        }
        t.calls(2);
    });
    m
}

fn read(m: &Machine, file: &str) -> String {
    fs::read_to_string(m.project().join(file)).unwrap()
}

fn found(core: &Aioptim, rule: RuleId) -> Finding {
    let report = core.findings(&last_30_days()).unwrap();
    let found = report.findings().find(|f| f.rule == rule).cloned();
    found.expect("a finding of this rule")
}

/// Previews and applies the fix of the only finding of this rule, and returns the fix's id.
fn apply(core: &Aioptim, rule: RuleId) -> String {
    let preview = core.preview(&found(core, rule)).unwrap();
    core.apply(&preview, now()).unwrap().id
}

fn undo(core: &Aioptim, fix: &str) {
    core.undo(&core.preview_undo(fix).unwrap()).unwrap();
}

#[test]
fn a_fix_is_shown_then_written_then_undone() {
    let m = re_reading();
    let before = "# Shop\n\n## Where things are\n\n- Docs: ask.\n\n## Commands\n\nmake\n";
    m.write("CLAUDE.md", before);
    let core = m.open();
    let finding = found(&core, RuleId::ReRead);
    let preview = core.preview(&finding).unwrap();
    assert_eq!(read(&m, "CLAUDE.md"), before, "a preview writes nothing");
    let [file] = preview.files.as_slice() else {
        panic!("{preview:#?}");
    };
    assert_eq!(
        (file.name.as_str(), file.change),
        ("CLAUDE.md", FileChange::Edit)
    );
    assert!(preview.always_loaded > 0 && !preview.global);
    let same = |l: &str| DiffLine::Same(l.to_owned());
    assert_eq!(
        file.lines,
        [
            DiffLine::Skip,
            same("## Where things are"),
            same(""),
            same("- Docs: ask."),
            DiffLine::Add(format!("- {LINE}")),
            same(""),
            same("## Commands"),
            same(""),
            DiffLine::Skip,
        ]
    );

    let applied = core.apply(&preview, now()).unwrap();
    assert_eq!(applied.id, finding.id);
    assert_eq!(applied.files, ["CLAUDE.md"]);
    let after = before.replace("- Docs: ask.\n", &format!("- Docs: ask.\n- {LINE}\n"));
    assert_eq!(read(&m, "CLAUDE.md"), after);
    assert!(!found(&core, RuleId::ReRead).is_open());

    let undo = core.preview_undo(&applied.id).unwrap();
    assert_eq!(undo.files[0].later_edits, LaterEdits::None);
    assert_eq!(
        read(&m, "CLAUDE.md"),
        after,
        "nor does the preview of an undo"
    );
    core.undo(&undo).unwrap();
    assert_eq!(read(&m, "CLAUDE.md"), before);
    assert!(core.applied().unwrap().is_empty());
    assert!(found(&core, RuleId::ReRead).applied.is_none());
}

#[test]
fn a_file_that_changed_since_is_refused_until_it_is_shown_again() {
    let m = re_reading();
    m.write("CLAUDE.md", "# Shop\n");
    let core = m.open();
    let finding = found(&core, RuleId::ReRead);
    let preview = core.preview(&finding).unwrap();
    m.write("CLAUDE.md", "# Shop, renamed\n");
    let refused = core.apply(&preview, now()).unwrap_err();
    assert!(
        matches!(&refused, Error::Changed(f) if f == "CLAUDE.md"),
        "{refused}"
    );
    assert_eq!(read(&m, "CLAUDE.md"), "# Shop, renamed\n");
    assert!(core.applied().unwrap().is_empty());

    fs::remove_file(m.project().join("CLAUDE.md")).unwrap();
    assert!(
        matches!(core.apply(&preview, now()), Err(Error::Changed(_))),
        "missing"
    );

    m.write("CLAUDE.md", "# Shop, renamed\n");
    core.apply(&core.preview(&finding).unwrap(), now()).unwrap();
    assert!(read(&m, "CLAUDE.md").starts_with("# Shop, renamed\n"));
}

#[test]
fn undo_keeps_what_was_edited_elsewhere_in_the_file() {
    let m = re_reading();
    m.write(
        "CLAUDE.md",
        "# Shop\n\nOne.\n\nTwo.\n\n## Where things are\n\nHere.\n",
    );
    let core = m.open();
    let fix = apply(&core, RuleId::ReRead);
    let edited = read(&m, "CLAUDE.md").replace("# Shop\n", "# Shop, renamed\n");
    m.write("CLAUDE.md", &edited);
    let preview = core.preview_undo(&fix).unwrap();
    assert_eq!(preview.files[0].later_edits, LaterEdits::Kept);
    core.undo(&preview).unwrap();
    assert_eq!(
        read(&m, "CLAUDE.md"),
        "# Shop, renamed\n\nOne.\n\nTwo.\n\n## Where things are\n\nHere.\n"
    );
}

#[test]
fn undo_says_when_it_drops_a_later_edit_of_the_same_lines() {
    let m = re_reading();
    m.write("CLAUDE.md", "## Where things are\n\nHere.\n");
    let core = m.open();
    let fix = apply(&core, RuleId::ReRead);
    let edited = read(&m, "CLAUDE.md").replace("search it", "grep it");
    m.write("CLAUDE.md", &edited);
    let preview = core.preview_undo(&fix).unwrap();
    assert_eq!(preview.files[0].later_edits, LaterEdits::Lost);
    let dropped = DiffLine::Remove(LINE.replace("search it", "grep it"));
    assert!(preview.files[0].lines.contains(&dropped), "{preview:#?}");

    // Edited once more while the user looks at the diff.
    m.write("CLAUDE.md", "something else\n");
    assert!(matches!(core.undo(&preview), Err(Error::Changed(_))));
    assert_eq!(read(&m, "CLAUDE.md"), "something else\n");

    undo(&core, &fix);
    assert_eq!(read(&m, "CLAUDE.md"), "## Where things are\n\nHere.\n");
}

#[test]
fn agents_md_is_the_single_source_and_claude_md_points_to_it() {
    let m = re_reading();
    m.write("AGENTS.md", "# Shop\n");
    m.write("CLAUDE.md", "Be brief.\n");
    let core = m.open();
    let fix = apply(&core, RuleId::ReRead);
    assert!(read(&m, "AGENTS.md").contains(LINE));
    assert_eq!(read(&m, "CLAUDE.md"), "Be brief.\n@AGENTS.md\n");
    undo(&core, &fix);
    assert_eq!(read(&m, "AGENTS.md"), "# Shop\n");
    assert_eq!(read(&m, "CLAUDE.md"), "Be brief.\n");

    m.write("CLAUDE.md", "@AGENTS.md\n");
    let preview = core.preview(&found(&core, RuleId::ReRead)).unwrap();
    assert_eq!(preview.files.len(), 1, "already pointed to");
}

#[test]
fn missing_files_are_made_and_undo_removes_them_with_their_folder() {
    let m = Machine::new();
    m.times(6, |t| {
        t.bash("git log --oneline -5", 11, "abc").waited(10);
        t.calls(1);
    });
    let core = m.open();
    let preview = core.preview(&found(&core, RuleId::ApprovalWait)).unwrap();
    assert_eq!(preview.files[0].change, FileChange::Create);
    let fix = core.apply(&preview, now()).unwrap().id;
    let settings: serde_json::Value =
        serde_json::from_str(&read(&m, ".claude/settings.json")).unwrap();
    assert_eq!(settings["permissions"]["allow"][0], "Bash(git log:*)");
    let undo = core.preview_undo(&fix).unwrap();
    assert_eq!(undo.files[0].change, FileChange::Delete);
    core.undo(&undo).unwrap();
    assert!(!m.project().join(".claude").exists());
}

#[test]
fn undo_brings_back_a_file_that_is_gone() {
    let m = re_reading();
    m.write("CLAUDE.md", "# Shop\n");
    let core = m.open();
    let fix = apply(&core, RuleId::ReRead);
    fs::remove_file(m.project().join("CLAUDE.md")).unwrap();
    undo(&core, &fix);
    assert_eq!(read(&m, "CLAUDE.md"), "# Shop\n");
}

#[test]
fn line_endings_and_a_missing_last_newline_are_kept() {
    let m = re_reading();
    let core = m.open();
    let before = "\u{feff}# Shop\r\n\r\n## Where things are\r\n\r\n- Docs: ask.";
    m.write("CLAUDE.md", before);
    let fix = apply(&core, RuleId::ReRead);
    assert_eq!(read(&m, "CLAUDE.md"), format!("{before}\r\n- {LINE}"));
    undo(&core, &fix);
    assert_eq!(read(&m, "CLAUDE.md"), before);
}

#[test]
fn the_first_line_after_a_byte_order_mark_can_be_changed() {
    let m = Machine::new();
    let before = "\u{feff}Main: `src/main.rs`\nSecond line.\n";
    m.write("CLAUDE.md", before);
    m.write("crates/app/main.rs", "");
    m.twice(|t| {
        t.calls(1);
    });
    let core = m.open();
    let fix = apply(&core, RuleId::StaleLine);
    assert_eq!(
        read(&m, "CLAUDE.md"),
        "\u{feff}Main: `crates/app/main.rs`\nSecond line.\n"
    );
    undo(&core, &fix);
    assert_eq!(read(&m, "CLAUDE.md"), before);
}

#[cfg(unix)]
#[test]
fn permissions_and_links_are_kept_and_a_read_only_file_is_refused() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let m = re_reading();
    m.write("AGENTS.md", "# Shop\n");
    let real = m.project().join("AGENTS.md");
    symlink("AGENTS.md", m.project().join("CLAUDE.md")).unwrap();
    let mode = |mode| fs::set_permissions(&real, fs::Permissions::from_mode(mode)).unwrap();
    let is = || fs::metadata(&real).unwrap().permissions().mode() & 0o777;
    mode(0o640);
    let core = m.open();
    let fix = apply(&core, RuleId::ReRead);
    assert!(read(&m, "AGENTS.md").contains(LINE));
    assert_eq!(is(), 0o640);
    assert!(m.project().join("CLAUDE.md").is_symlink());
    undo(&core, &fix);
    assert_eq!((read(&m, "AGENTS.md").as_str(), is()), ("# Shop\n", 0o640));

    // The backup can hold what the file kept private.
    let fix = apply(&core, RuleId::ReRead);
    let backup = m.data.path().join("backups").join(&fix);
    let mode_of = |p: &std::path::Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode_of(&backup), 0o700);
    undo(&core, &fix);

    mode(0o440);
    let preview = core.preview(&found(&core, RuleId::ReRead)).unwrap();
    let refused = core.apply(&preview, now()).unwrap_err();
    assert!(refused.to_string().contains("read-only"), "{refused}");
    assert_eq!((read(&m, "AGENTS.md").as_str(), is()), ("# Shop\n", 0o440));
    assert!(core.applied().unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn when_one_file_of_a_fix_fails_the_others_are_put_back() {
    use std::os::unix::fs::PermissionsExt;
    let m = re_reading();
    m.write("AGENTS.md", "# Shop\n");
    m.write("CLAUDE.md", "Be brief.\n");
    let locked = m.project().join("CLAUDE.md");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o444)).unwrap();
    let core = m.open();
    let preview = core.preview(&found(&core, RuleId::ReRead)).unwrap();
    assert!(core.apply(&preview, now()).is_err());
    assert_eq!(read(&m, "AGENTS.md"), "# Shop\n");
    assert!(core.applied().unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn a_file_linked_to_the_users_own_setup_is_global_also_in_an_undo() {
    use std::os::unix::fs::symlink;
    let dead = "Main: `src/main.rs`\n";
    // The file is a link, or the folder it is in.
    for (link, to) in [("CLAUDE.md", ".claude/CLAUDE.md"), (".claude", ".claude")] {
        let m = re_reading();
        m.write_user("CLAUDE.md", dead);
        m.write("crates/app/main.rs", "");
        symlink(m.home.path().join(to), m.project().join(link)).unwrap();
        let core = m.open();
        let finding = found(&core, RuleId::StaleLine);
        assert!(finding.fix.global && !finding.global, "{link}");
        let preview = core.preview(&finding).unwrap();
        assert!(preview.global, "{link}");
        let fix = core.apply(&preview, now()).unwrap().id;
        assert!(core.preview_undo(&fix).unwrap().global, "{link}");
    }
}

#[test]
fn a_project_setting_in_the_users_own_file_is_not_global() {
    let m = Machine::new();
    let key = m.project().display().to_string();
    let config = serde_json::json!({"projects": {key: {"mcpServers": {"db": {"command": "db"}}}}});
    common::write(&m.home.path().join(".claude.json"), &config.to_string());
    m.times(10, |t| {
        t.read("a.rs", 10).calls(1);
    });
    let core = m.open();
    let finding = found(&core, RuleId::UnusedMcp);
    assert_eq!(finding.fix.target.as_deref(), Some("~/.claude.json"));
    assert!(!finding.fix.global);
    let preview = core.preview(&finding).unwrap();
    assert!(!preview.global);
    let fix = core.apply(&preview, now()).unwrap().id;
    assert!(!core.preview_undo(&fix).unwrap().global);
}

/// Ten sessions that loaded a server nobody called, set up in `file`.
fn unused_server(harness_file: &str, text: &str) -> Machine {
    let m = Machine::new();
    m.write(harness_file, text);
    m.times(10, |t| {
        t.read("a.rs", 10).calls(1);
    });
    m
}

#[test]
fn a_key_leaves_json_without_touching_the_rest_or_showing_a_secret() {
    let secret = "sk-ant-api03-hJ7qX2vL9mRt4WbZhJ7qX2vL9mRt4WbZ";
    let config = format!(
        "{{\n  \"zeta\": 1,\n  \"mcpServers\": {{\n    \"db\": {{\n      \"command\": \"db\",\n      \
         \"env\": {{\"KEY\": \"{secret}\"}}\n    }}\n  }},\n  \"alpha\":   [1,2]\n}}\n"
    );
    let m = unused_server(".mcp.json", &config);
    let core = m.open();
    let preview = core.preview(&found(&core, RuleId::UnusedMcp)).unwrap();
    let shown = format!("{:?}", preview.files);
    assert!(
        shown.contains("…████████") && !shown.contains(secret),
        "{shown}"
    );
    let fix = core.apply(&preview, now()).unwrap().id;
    let after = read(&m, ".mcp.json");
    assert!(
        after.starts_with("{\n  \"zeta\": 1,\n  \"mcpServers\": {"),
        "{after}"
    );
    assert!(after.ends_with("},\n  \"alpha\":   [1,2]\n}\n"), "{after}");
    assert!(!after.contains("\"db\""), "{after}");
    undo(&core, &fix);
    assert_eq!(read(&m, ".mcp.json"), config);
}

#[test]
fn a_finding_older_than_the_file_is_refused() {
    let m = Machine::new();
    m.write("CLAUDE.md", "Main: `src/main.rs`\n");
    m.write("crates/app/main.rs", "");
    m.twice(|t| {
        t.calls(1);
    });
    let core = m.open();
    let finding = found(&core, RuleId::StaleLine);
    m.write("CLAUDE.md", "A new first line.\nMain: `src/main.rs`\n");
    assert!(matches!(core.preview(&finding), Err(Error::Changed(_))));
    apply(&core, RuleId::StaleLine);
    assert_eq!(
        read(&m, "CLAUDE.md"),
        "A new first line.\nMain: `crates/app/main.rs`\n"
    );
}

#[test]
fn an_unknown_fix_or_one_that_leads_out_of_the_backups_is_refused() {
    let m = Machine::new();
    let core = m.open();
    for id in ["", "12345678", "../backups", "..", "/etc"] {
        assert!(matches!(core.preview_undo(id), Err(Error::Fix(_))), "{id}");
    }
}

#[test]
fn toml_keeps_its_comments_and_a_global_fix_says_so() {
    let m = Machine::new();
    let config = "# mine\nmodel = \"gpt\"\n\n[mcp_servers.figma]\ncommand = \"npx\"\n\n[mcp_servers.figma.env]\nA = \"b\"\n\n[tui] # last\ntheme = 'x'\n";
    let file = m.home.path().join(".codex/config.toml");
    common::write(&file, config);
    for n in 1..=10 {
        let mut r = Rollout::new(n, &m.project());
        r.exec("ls", 0, 1, "a").calls(1);
        r.save(m.home.path());
    }
    let core = m.open();
    let preview = core.preview(&found(&core, RuleId::UnusedMcp)).unwrap();
    assert!(preview.global);
    assert_eq!(preview.files[0].name, "~/.codex/config.toml");
    let fix = core.apply(&preview, now()).unwrap().id;
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "# mine\nmodel = \"gpt\"\n\n[tui] # last\ntheme = 'x'\n"
    );
    undo(&core, &fix);
    assert_eq!(fs::read_to_string(&file).unwrap(), config);
}

#[test]
fn a_skill_is_made_manual_in_its_front_matter() {
    let m = Machine::new();
    let skill = "---\nname: release\ndescription: Cut a release.\n---\nSteps\n";
    m.write_user("skills/release/SKILL.md", skill);
    m.times(10, |t| {
        t.attachment(serde_json::json!({"type": "skill_listing", "names": ["release"]}));
        t.calls(1);
    });
    let core = m.open();
    apply(&core, RuleId::UnusedSkill);
    let file = m.home.path().join(".claude/skills/release/SKILL.md");
    assert_eq!(
        fs::read_to_string(file).unwrap(),
        skill.replace("e.\n---", "e.\ndisable-model-invocation: true\n---")
    );
}
