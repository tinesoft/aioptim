//! Before and after: whether the fixes that were applied work.

mod common;

use aioptim_core::{AppliedFix, Finding, FixKind, FixResult, RuleId};
use chrono::Duration;
use common::{now, Machine, Transcript};
use serde_json::json;

/// `n` sessions, `days` ago, that each read one file again `again` times.
fn sessions(m: &Machine, name: &str, n: usize, days: i64, again: usize) {
    for i in 0..n {
        let mut t = Transcript::new(&format!("{name}{i}"), &m.project(), days);
        for _ in 0..=again {
            t.read("src/app.rs", 5000);
        }
        t.calls(2).save(m.home.path());
    }
}

/// Applies the fix of a re-read 10 days ago, after sessions that read the file again 5 times.
fn fixed() -> Machine {
    let m = Machine::new();
    m.write("CLAUDE.md", "# Shop\n");
    sessions(&m, "before", 4, 20, 5);
    let finding = m.finding(RuleId::ReRead);
    let core = m.open();
    let preview = core.preview(&finding).unwrap();
    let applied = core.apply(&preview, now() - Duration::days(10)).unwrap();
    assert_eq!((applied.before, applied.sessions_before), (5.0, 4));
    assert_eq!((applied.after, applied.sessions), (None, 0));
    m
}

fn result(m: &Machine) -> AppliedFix {
    let mut all = m.open().applied().unwrap();
    assert_eq!(all.len(), 1, "{all:#?}");
    all.remove(0)
}

fn reopened(m: &Machine) -> Finding {
    let f = m.finding(RuleId::ReRead);
    assert!(f.is_open());
    f
}

#[test]
fn nine_sessions_are_too_early_and_ten_are_enough() {
    let m = fixed();
    sessions(&m, "after", 9, 2, 3);
    assert_eq!(result(&m).result, FixResult::TooEarly);
    assert_eq!(result(&m).after, None);
    assert!(!m.finding(RuleId::ReRead).is_open(), "it may still work");

    sessions(&m, "last", 1, 1, 3);
    let r = result(&m);
    assert_eq!((r.result, r.sessions), (FixResult::Lower, 10));
    assert_eq!((r.before, r.after, r.unit), (5.0, Some(3.0), "re-reads"));
    assert_eq!(r.trend_before, [5.0; 4]);
    assert_eq!(r.trend_after, [3.0; 6]);
    assert!(!m.finding(RuleId::ReRead).is_open());
}

#[test]
fn a_fifth_less_or_more_is_a_change() {
    // Ten sessions with 40, 41, 59 and 60 re-reads in all, against 5 a session before.
    for (fives, others, reads, want) in [
        (0, 10, 4, FixResult::Lower),
        (1, 9, 4, FixResult::NoChange),
        (1, 9, 6, FixResult::NoChange),
        (0, 10, 6, FixResult::Higher),
    ] {
        let m = fixed();
        sessions(&m, "same", fives, 3, 5);
        sessions(&m, "other", others, 2, reads);
        assert_eq!(result(&m).result, want, "{others} sessions with {reads}");
    }
}

#[test]
fn without_the_problem_before_the_fix_there_is_no_verdict() {
    // The sessions that show it are 40 days older than the fix. After it, it never happens.
    for quiet in [0, 3] {
        let m = Machine::new();
        m.write("CLAUDE.md", "# Shop\n");
        sessions(&m, "old", 4, 50, 5);
        let core = m.open();
        let report = core.findings(&aioptim_core::Filter::default()).unwrap();
        let finding = report.findings().find(|f| f.rule == RuleId::ReRead);
        let preview = core.preview(finding.unwrap()).unwrap();
        core.apply(&preview, now() - Duration::days(10)).unwrap();
        sessions(&m, "quiet", quiet, 20, 0);
        sessions(&m, "after", 10, 2, 0);
        let r = result(&m);
        assert_eq!(r.result, FixResult::NotMeasured, "{quiet} quiet sessions");
        assert_eq!(r.after, None);
        assert!(!r.failed());
    }
}

#[test]
fn only_the_30_days_before_count() {
    let m = fixed();
    // 41 days ago is 31 days before the fix.
    sessions(&m, "old", 5, 41, 9);
    assert_eq!((result(&m).before, result(&m).sessions_before), (5.0, 4));
}

#[test]
fn a_line_that_changed_nothing_is_followed_by_a_check() {
    let m = fixed();
    sessions(&m, "after", 10, 2, 5);
    let f = reopened(&m);
    assert_eq!(f.applied.as_ref().unwrap().result, FixResult::NoChange);
    assert_eq!(f.fix.kind, FixKind::Check);
    assert_eq!(f.fix.always_loaded, 0);
    let brief = f.fix.brief.unwrap();
    assert!(
        brief.contains("hook") && brief.contains("CLAUDE.md") && brief.contains("`src/app.rs`"),
        "{brief}"
    );
}

#[test]
fn a_setup_problem_is_gone_or_still_there() {
    let m = Machine::new();
    m.write("CLAUDE.md", "Main: `src/main.rs`\n");
    m.write("crates/app/main.rs", "");
    sessions(&m, "before", 2, 20, 1);
    let core = m.open();
    let preview = core.preview(&m.finding(RuleId::StaleLine)).unwrap();
    core.apply(&preview, now() - Duration::days(10)).unwrap();
    sessions(&m, "after", 10, 2, 1);
    let r = result(&m);
    assert_eq!((r.before, r.after), (1.0, Some(0.0)));
    assert_eq!(r.result, FixResult::Lower);

    // Somebody put it back.
    m.write("CLAUDE.md", "Main: `src/main.rs`\n");
    assert_eq!(result(&m).result, FixResult::NoChange);
    let f = m.finding(RuleId::StaleLine);
    assert!(f.is_open() && !f.fix.edits.is_empty());
    let again = m.open();
    let second = again.apply(&again.preview(&f).unwrap(), now()).unwrap();
    assert_eq!(second.id, format!("{}-2", f.id));
}

#[test]
fn a_habit_is_marked_as_done_and_measured() {
    let m = Machine::new();
    let switch = |name: &str, n: usize, days: i64, changes: bool| {
        for i in 0..n {
            let mut t = Transcript::new(&format!("{name}{i}"), &m.project(), days);
            let text = json!([{"type": "text", "text": "ok"}]);
            t.call_with((0, 10, 0, 50_000), text.clone()).wait(30);
            if changes {
                t.model("claude-sonnet-5-6")
                    .call_with((0, 10, 0, 51_000), text);
            }
            t.save(m.home.path());
        }
    };
    switch("before", 3, 20, true);
    let core = m.open();
    let f = m.finding(RuleId::CacheBreak);
    assert_eq!(f.fix.kind, FixKind::Habit);
    assert!(core.preview(&f).is_err(), "there is no file to change");
    let done = core.mark_done(&f, now() - Duration::days(10)).unwrap();
    assert!(done.files.is_empty());
    assert!(core.mark_done(&f, now()).is_err(), "twice");
    switch("after", 10, 2, false);
    let r = result(&m);
    assert_eq!((r.result, r.after), (FixResult::Lower, Some(0.0)));

    let core = m.open();
    let undo = core.preview_undo(&done.id).unwrap();
    assert!(undo.files.is_empty());
    core.undo(&undo).unwrap();
    assert!(core.applied().unwrap().is_empty());
}
