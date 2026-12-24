//! The rules on searching, undoing and waiting: a case that fires, one just under the limit and
//! one that must stay silent for each.

mod common;

use aioptim_core::{Change, FixKind, RuleId};
use common::{Machine, Transcript};
use serde_json::json;

// ── long search ──────────────────────────────────────────────────────────────

/// `n` searches and reads, then an edit of `file`.
fn searches(t: &mut Transcript, n: usize, file: &str) {
    for i in 0..n {
        match i % 3 {
            0 => t.tool("Grep", json!({"pattern": i}), 1, "src/x.rs", false),
            1 => t.bash(&format!("sed -n '1,40p' lib/f{i}.rs"), 1, "code"),
            _ => t.read(&format!("lib/f{i}.rs"), 3000),
        };
    }
    t.edit(file).calls(1);
}

#[test]
fn fifteen_calls_before_the_first_edit_in_the_same_folder_are_a_finding() {
    let m = Machine::new();
    m.twice(|t| searches(t, 15, "src/billing/tax.rs"));
    let f = m.finding(RuleId::LongSearch);
    assert_eq!(f.title, "Point to src/billing");
    assert_eq!(f.evidence[0].label, "15 calls before the first edit");
    assert_eq!(f.fix.kind, FixKind::Pointer);
    assert!(f.saving.tokens.unwrap() > 0);
    // Nobody but a reader of the folder can say what it is for, so no line is written.
    assert!(f.fix.edits.is_empty() && f.fix.diff.is_empty());
    let brief = f.fix.brief.unwrap();
    assert!(brief.contains("what it is for"), "{brief}");
}

#[test]
fn fourteen_calls_or_edits_in_different_folders_are_no_long_search() {
    let m = Machine::new();
    m.twice(|t| searches(t, 14, "src/billing/tax.rs"));
    assert!(m.findings(RuleId::LongSearch).is_empty());

    let m = Machine::new();
    for (id, file) in [("a", "src/billing/tax.rs"), ("b", "src/users/name.rs")] {
        let mut t = m.session(id);
        searches(&mut t, 20, file);
        t.save(m.home.path());
    }
    assert!(m.findings(RuleId::LongSearch).is_empty());
}

// ── empty search ─────────────────────────────────────────────────────────────

fn finds_nothing(t: &mut Transcript, n: usize) {
    for i in 0..n {
        t.grep_nothing(&format!("Invoice{i}"));
    }
}

#[test]
fn five_searches_that_find_nothing_are_a_finding() {
    let m = Machine::new();
    m.twice(|t| {
        finds_nothing(t, 5);
        t.edit("src/a.rs").calls(1);
    });
    let f = m.finding(RuleId::EmptySearch);
    assert_eq!(f.evidence[0].label, "5 found nothing");
    assert_eq!(f.fix.kind, FixKind::Pointer);
    // Which name is missing can't be known, so there is only a brief.
    assert!(f.fix.edits.is_empty() && f.fix.brief.is_some());
}

#[test]
fn four_empty_searches_or_five_after_an_edit_are_fine() {
    let m = Machine::new();
    m.twice(|t| {
        finds_nothing(t, 4);
        t.tool("Grep", json!({"pattern": "x"}), 1, "src/a.rs", false);
        // After a rename, nothing should be left.
        t.edit("src/a.rs");
        finds_nothing(t, 5);
        t.calls(1);
    });
    assert!(m.findings(RuleId::EmptySearch).is_empty());
}

// ── edit and revert ──────────────────────────────────────────────────────────

#[test]
fn a_file_put_back_twice_is_a_finding() {
    let m = Machine::new();
    m.twice(|t| {
        t.replace("src/cache.rs", "ttl = 5", "ttl = 60");
        t.replace("src/cache.rs", "ttl = 60", "ttl = 5");
        t.replace("src/cache.rs", "lock()", "try_lock()");
        t.bash("git checkout -- src/cache.rs", 1, "").calls(1);
    });
    let f = m.finding(RuleId::EditRevert);
    assert_eq!(f.title, "Explain the constraint in src/cache.rs");
    assert_eq!(f.evidence[0].label, "2 reverts");
    assert!(f.possible.is_some() && f.fix.brief.is_some());
}

#[test]
fn one_revert_or_edits_that_go_on_are_fine() {
    let m = Machine::new();
    m.twice(|t| {
        t.replace("src/cache.rs", "ttl = 5", "ttl = 60");
        t.bash("git restore src/cache.rs", 1, "");
        // Nothing to put back.
        t.bash("git restore src/cache.rs", 1, "");
        t.replace("src/b.rs", "one", "two");
        t.replace("src/b.rs", "two", "three");
        t.replace("src/b.rs", "three", "four").calls(1);
    });
    assert!(m.findings(RuleId::EditRevert).is_empty());
}

// ── serial calls ─────────────────────────────────────────────────────────────

fn reads(t: &mut Transcript, n: usize) {
    for i in 0..n {
        t.read(&format!("src/f{i}.rs"), 500);
    }
}

#[test]
fn four_files_read_one_by_one_are_a_finding() {
    let m = Machine::new();
    m.twice(|t| {
        t.calls(5);
        reads(t, 4);
        t.calls(1);
    });
    let f = m.finding(RuleId::SerialCalls);
    assert_eq!(f.title, "Read several files in one step");
    assert_eq!(f.evidence[0].label, "4 reads in a row");
    assert!(f.possible.is_some());
}

#[test]
fn three_reads_in_a_row_or_a_search_between_them_are_fine() {
    let m = Machine::new();
    m.twice(|t| {
        t.calls(5);
        reads(t, 3);
        t.tool("Grep", json!({"pattern": "x"}), 1, "src/z.rs", false);
        reads(t, 3);
        t.calls(1);
    });
    assert!(m.findings(RuleId::SerialCalls).is_empty());
}

#[test]
fn files_read_in_one_response_are_not_serial() {
    let m = Machine::new();
    m.twice(|t| {
        t.calls(5);
        for turn in 0..2 {
            let ids: Vec<String> = (0..3).map(|i| format!("toolu_p{turn}{i}")).collect();
            let content: Vec<_> = ids
                .iter()
                .map(|id| {
                    json!({"type": "tool_use", "id": id, "name": "Read",
                        "input": {"file_path": m.project().join(id)}})
                })
                .collect();
            t.call_with((0, 100, 5000, 1000), json!(content));
            for id in &ids {
                t.record(
                    json!({"type": "user", "message": {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": id, "content": "code"}]}}),
                );
            }
        }
        t.calls(1);
    });
    assert!(m.findings(RuleId::SerialCalls).is_empty());
}

// ── approval wait ────────────────────────────────────────────────────────────

#[test]
fn a_command_that_only_reads_and_waits_in_5_sessions_gets_allowed() {
    let m = Machine::new();
    m.times(5, |t| {
        t.bash("git log --oneline -5", 11, "abc").waited(10);
        t.calls(1);
    });
    let f = m.finding(RuleId::ApprovalWait);
    assert_eq!(f.title, "Allow `git log` without asking");
    assert_eq!(f.evidence[0].label, "waited 1×, 10s in all");
    assert_eq!(f.fix.kind, FixKind::Config);
    assert_eq!(f.fix.edits[0].file, ".claude/settings.json");
    assert_eq!(
        f.fix.edits[0].change,
        Change::AddToList {
            path: vec!["permissions".into(), "allow".into()],
            value: "Bash(git log:*)".into()
        }
    );
    // Allowed since then: nothing is left to fix.
    m.write(
        ".claude/settings.json",
        r#"{"permissions": {"allow": ["Bash(git log:*)"]}}"#,
    );
    assert!(m.findings(RuleId::ApprovalWait).is_empty());
}

#[test]
fn four_sessions_short_waits_and_commands_that_change_things_are_fine() {
    let m = Machine::new();
    m.times(4, |t| {
        t.bash("git log --oneline -5", 11, "abc").waited(10);
        t.calls(1);
    });
    assert!(m.findings(RuleId::ApprovalWait).is_empty());

    let m = Machine::new();
    m.times(6, |t| {
        t.bash("git status", 10, "clean").waited(9);
        t.bash("git push", 31, "ok").waited(30);
        t.bash("git log > log.txt", 31, "").waited(30);
        t.bash("git diff && rm -r out", 31, "").waited(30);
        t.calls(1);
    });
    assert!(m.findings(RuleId::ApprovalWait).is_empty());
}
