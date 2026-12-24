//! Applying a fix and undoing it, on a fake home: what is shown, what is written, and when it is
//! refused.

mod common;

use std::fs;

use aioptim_core::{Aioptim, DiffLine, Error, FileChange, Finding, LaterEdits, RuleId};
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
