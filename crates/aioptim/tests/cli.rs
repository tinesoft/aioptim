//! The command line, as a user or a script runs it. The sessions are dated around 2026-12-10,
//! so every run looks at all of them.

mod common;

use common::transcript::output;
use common::{write, Machine, Transcript};
use serde_json::json;

#[test]
fn findings_show_what_to_change_and_the_sessions_behind_it() {
    let m = Machine::with_findings();
    let out = m.ok(&["findings", "--since", "all"]);
    for part in [
        "~/code/shop\n2 sessions · ",
        "▲ high    Stop re-reading src/app.rs",
        "re-read · 2 sessions · saves up to ",
        "Fix (pointer in CLAUDE.md): ",
        "+ `src/app.rs`: search it for the part you need, then read only those lines.",
        "2026-12-09  cla  read 3×  please do s1",
        "Fix 2 paths in CLAUDE.md that do not exist",
        "- Main: `src/main.rs`",
        "+ Main: `crates/app/main.rs`",
        "Savings are estimates",
    ] {
        let out = out.replace('\\', "/");
        assert!(out.contains(part), "missing {part:?} in:\n{out}");
    }
    assert!(!out.contains('\x1b'), "colours without a terminal");
    assert_eq!(out, m.ok(&["--since", "all"]), "findings is the default");
}

#[test]
fn a_saving_nobody_recorded_shows_as_a_dash() {
    let m = Machine::new();
    for id in ["s1", "s2"] {
        let mut t = Transcript::new(id, &m.project(), 1);
        for n in 0..3 {
            let tool = json!({"type": "tool_use", "id": n.to_string(), "name": "Read",
                "input": {"file_path": m.project().join("b.rs")}});
            t.record(
                json!({"type": "assistant", "message": {"id": format!("{id}-{n}"),
                "role": "assistant", "model": "claude-opus-5-6", "content": [tool]}}),
            );
            let result = json!({"type": "tool_result", "tool_use_id": n.to_string(),
                "content": output(1000)});
            t.record(json!({"type": "user", "message": {"role": "user", "content": [result]}}));
        }
        t.save(m.home.path());
    }
    let out = m.ok(&["findings", "--since", "all"]);
    assert!(
        out.contains("re-read · 2 sessions · saves — tokens"),
        "{out}"
    );
}

#[test]
fn json_gives_one_finding_per_line() {
    let m = Machine::with_findings();
    let out = m.ok(&["findings", "--since", "all", "--json"]);
    let findings: Vec<serde_json::Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(findings.len(), 2);
    assert_eq!(findings[0]["rule"], "re-read");
    assert_eq!(findings[0]["group"], "tokens");
    assert_eq!(findings[0]["impact"], "high");
    assert_eq!(findings[0]["harnesses"][0], "cla");
    assert_eq!(findings[0]["fix"]["diff"][0]["change"], "add");
    assert!(findings[0]["saving"]["tokens"].as_u64().unwrap() > 0);
    assert_eq!(findings[0]["id"].as_str().unwrap().len(), 8);
}

#[test]
fn findings_about_the_users_own_setup_have_a_section_of_their_own() {
    let m = Machine::new();
    let bare = "# Me\n\n- Never mock the database.\n";
    write(&m.home.path().join(".claude/CLAUDE.md"), bare);
    for id in ["s1", "s2"] {
        let mut t = Transcript::new(id, &m.project(), 1);
        t.calls(1).save(m.home.path());
    }
    let out = m.ok(&["findings", "--since", "all"]);
    let (_, global) = out.split_once("Your global setup (every project)").unwrap();
    assert!(global.contains("Say what to do instead, in ~/.claude/CLAUDE.md"));

    let json = m.ok(&["findings", "--since", "all", "--json"]);
    let finding: serde_json::Value = serde_json::from_str(json.trim()).unwrap();
    assert_eq!(finding["rule"], "bare-prohibition");
    assert_eq!(finding["global"], true);
    assert!(finding["fix"]["brief"].is_string());
}

#[test]
fn a_project_and_a_limit_narrow_the_findings() {
    let m = Machine::with_findings();
    let lines = |args: &[&str]| {
        let mut all = vec!["findings", "--since", "all", "--json"];
        all.extend(args);
        m.ok(&all).lines().count()
    };
    assert_eq!(lines(&["--project", "."]), 2);
    assert_eq!(lines(&["--project", "src"]), 2, "a folder in the project");
    assert_eq!(lines(&["--project", "/elsewhere"]), 0);
    assert_eq!(lines(&["--harness", "cdx,opc"]), 0);
    // Costly enough to show from one session, unlike the dead paths.
    assert_eq!(lines(&["--min-sessions", "3"]), 1);
}

#[test]
fn an_empty_machine_says_what_to_do_next() {
    let m = Machine::new();
    let out = m.ok(&[]);
    assert_eq!(
        out,
        "No sessions found in the last 30 days.\nSee what aioptim can read with: aioptim sources\n"
    );
}

#[test]
fn sources_show_what_was_found() {
    let m = Machine::with_findings();
    let out = m.ok(&["sources"]).replace('\\', "/");
    assert_eq!(out.lines().count(), 20);
    let claude = out.lines().nth(1).unwrap();
    assert!(claude.starts_with("cla  Claude Code"), "{claude}");
    assert!(claude.ends_with("2  ~/.claude/projects"), "{claude}");
    let json = m.ok(&["sources", "--json"]);
    assert_eq!(json.lines().count(), 19);
    let unread = json.matches("\"supported\":false").count();
    assert_eq!(out.matches("not read yet").count(), unread);
}

#[test]
fn prices_are_dated_and_never_updated_by_a_script() {
    let m = Machine::new();
    assert!(m
        .ok(&["prices"])
        .contains("model prices from https://models.dev, dated 20"));
    let out = m.run(&["prices", "update"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("needs a terminal"));
}

#[test]
fn a_wrong_argument_exits_with_2() {
    let m = Machine::new();
    for args in [
        &["--since", "soon"][..],
        &["--harness", "nope"],
        &["--min-sessions", "0"],
        &["nothing"],
    ] {
        assert_eq!(m.run(args).status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn a_bad_setting_is_reported_and_does_not_stop_it() {
    let m = Machine::with_findings();
    common::write(&m.data.path().join("config.toml"), "min_sessions = 0\n");
    let out = m.run(&["--since", "all"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("min_sessions must be a number from 1"));
}

/// Each harness with its tier, and each rule: the README's tables follow
/// the code.
#[test]
fn the_readme_lists_every_harness_and_rule() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let readme = std::fs::read_to_string(root.join("README.md")).unwrap();
    let rows: Vec<Vec<&str>> = readme
        .lines()
        .filter(|l| l.starts_with('|'))
        .map(|l| l.trim_matches('|').split('|').map(str::trim).collect())
        .collect();
    let sources = Machine::new().ok(&["sources"]);
    for h in aioptim_core::HarnessId::all() {
        let code = format!("`{}`", h.code);
        let row = rows.iter().find(|r| r.get(1) == Some(&code.as_str()));
        let row = row.unwrap_or_else(|| panic!("{} is not in the README", h.name));
        let line = sources.lines().find(|l| l.starts_with(h.code)).unwrap();
        assert_eq!(row[0], h.name);
        assert!(line.contains(&format!(" {} ", row[2])), "{row:?}: {line}");
    }
    let rules = aioptim_core::RuleId::ALL.into_iter();
    for rule in rules.filter(|r| !r.is_retro()) {
        let name = format!("`{}`", rule.name());
        assert!(rows.iter().any(|r| r[0] == name), "{name}");
    }
}
