//! Zed's threads, which have one sum of tokens each and no times.

mod common;

use aioptim_core::{Aioptim, HarnessId, RuleId, SourceReport, Tier};
use common::opencode::MODEL;
use common::zed::{database, root, Thread};
use common::{output, Machine};
use serde_json::json;

fn source(core: &Aioptim) -> SourceReport {
    let mut all = core.sources().unwrap().into_iter();
    all.find(|s| s.harness == HarnessId::Zed).unwrap()
}

/// Two threads built the same way, stored in each of the two ways.
fn threads(build: impl Fn(&mut Thread)) -> Machine {
    let m = Machine::new();
    let db = database(m.home.path());
    for (id, data_type) in [("a", "zstd"), ("b", "json")] {
        let mut thread = Thread::new(id, &m.project());
        build(&mut thread);
        thread.save(&db, data_type);
    }
    m
}

#[test]
fn a_thread_has_the_sum_of_its_tokens() {
    let m = Machine::new();
    m.config(&format!(
        "[prices.\"{MODEL}\"]\ninput = 1.0\noutput = 10.0\ncache_read = 0.1\ncache_write = 2.0\n"
    ));
    let mut thread = Thread::new("a", &m.project());
    thread.tokens = (1000, 100, 10_000, 500);
    thread.calls(2).save(&database(m.home.path()), "zstd");
    let p = m.only();
    // The folder opened first, not the first by name.
    assert_eq!(p.path, m.project().display().to_string());
    assert_eq!((p.sessions, p.tokens), (1, Some(4000)));
    let zed = source(&m.open());
    assert_eq!((zed.supported, zed.tier), (true, Tier::Tokens));
}

#[test]
fn a_file_read_again_is_a_re_read() {
    let m = threads(|t| {
        for _ in 0..3 {
            // Zed names a file by its folder.
            t.read("shop/src/a.rs", &output(5000));
            // An edit in between is a reason to read again.
            t.read("shop/b.rs", &output(5000));
            t.tool("edit_file", json!({"path": "shop/b.rs"}), false, "Edited");
        }
        t.calls(1);
    });
    let f = m.finding(RuleId::ReRead);
    assert_eq!(f.title, "Stop re-reading src/a.rs");
    assert!(f.evidence[0].title.as_ref().unwrap().starts_with("Talk "));
}

#[test]
fn an_outline_does_not_cover_the_file() {
    let m = threads(|t| {
        let outline = format!("SUCCESS: File outline retrieved. {}", output(5000));
        t.read("shop/a.rs", &outline);
        for from in [100, 300] {
            let lines = json!({"path": "shop/a.rs", "start_line": from, "end_line": from + 100});
            t.tool("read_file", lines, false, &output(1000));
        }
        t.calls(1);
    });
    assert!(m.findings(RuleId::ReRead).is_empty());
}

#[test]
fn a_command_that_exits_with_an_error_has_failed() {
    let m = threads(|t| {
        for _ in 0..3 {
            let failed = "Command \"make e2e\" failed with exit code 2.\n\n\
                ```\nerror: connection refused\n```";
            t.tool("terminal", json!({"command": "make e2e"}), false, failed);
            let printed = "```\nCommand \"x\" failed with exit code 2.\nerror: no\n```";
            t.tool("terminal", json!({"command": "make log"}), false, printed);
            let refused = "Permission to run tool denied by user";
            t.tool("terminal", json!({"command": "make x"}), true, refused);
        }
        t.calls(1);
    });
    let f = m.finding(RuleId::RetryLoop);
    assert_eq!(f.title, "Fix what makes `make e2e` fail");
    assert!(f.why.contains("connection refused"), "{}", f.why);
}

#[test]
fn a_file_read_after_a_compaction_is_no_re_read() {
    let m = threads(|t| {
        for _ in 0..3 {
            t.read("shop/a.rs", &output(5000));
            t.messages
                .push(json!({"Compaction": {"Summary": "We did it."}}));
        }
        t.calls(1);
    });
    assert!(m.findings(RuleId::ReRead).is_empty());
}

#[test]
fn a_subagent_counts_with_its_parent() {
    let m = Machine::new();
    let db = database(m.home.path());
    Thread::new("a", &m.project()).calls(1).save(&db, "zstd");
    let mut child = Thread::new("b", &m.project());
    child.parent = Some("a".to_owned());
    child.calls(1).save(&db, "zstd");
    assert_eq!(m.only().sessions, 1);
}

#[test]
fn what_cannot_be_read_is_reported() {
    let m = Machine::new();
    let db = database(m.home.path());
    Thread::new("a", &m.project()).calls(1).save(&db, "zstd");
    let mut newer = Thread::new("b", &m.project());
    newer.version = "0.4.0";
    newer.calls(1).save(&db, "zstd");
    let zed = source(&m.open());
    assert_eq!((zed.sessions, zed.stores), (1, vec![root(m.home.path())]));
    assert_eq!(zed.problems, ["unknown format: threads of version 0.4.0"]);
    db.execute_batch(
        "DELETE FROM threads WHERE id = 'b'; UPDATE threads SET data = x'00' WHERE id = 'a'",
    )
    .unwrap();
    let zed = source(&m.open());
    assert!(zed.problems[0].starts_with("1 unreadable record (a: "));
}

#[test]
fn what_the_user_says_and_what_an_edit_replaces_are_read() {
    let change = |old: &str, new: &str| json!({"path": "shop/a.rs", "edits": [{"old_text": old, "new_text": new}]});
    let m = threads(|t| {
        for n in 0..5 {
            t.tool(
                "grep",
                json!({"regex": format!("Invoice{n}")}),
                false,
                "No matches found",
            );
        }
        for _ in 0..2 {
            t.tool("edit_file", change("one", "two"), false, "Edited");
            t.tool("edit_file", change("two", "one"), false, "Edited");
        }
        let said = "No, don't mock the postgres database in tests.";
        let file = json!({"Mention": {"uri": {}, "content": "never do this"}});
        let content = json!([{"Text": said}, file]);
        t.messages
            .push(json!({"User": {"id": "u2", "content": content}}));
        t.calls(1);
    });
    assert_eq!(m.findings(RuleId::EditRevert).len(), 1);
    assert_eq!(m.findings(RuleId::EmptySearch).len(), 1);
    let f = m.finding(RuleId::RepeatedCorrection);
    assert!(
        f.title.contains("mock the postgres database"),
        "{}",
        f.title
    );
}
