//! Kilo Code stores: the database it shares the shape of with opencode, and the task folders of its
//! archived extension.

mod common;

use std::path::PathBuf;

use aioptim_core::{Aioptim, Env, HarnessId, RuleId, SourceReport};
use common::opencode::{open, Chat, MODEL};
use common::task::{extension, Kind, Task};
use common::{output, Machine};
use serde_json::json;

const PRICES: &str = "input = 1.0\noutput = 10.0\ncache_read = 0.1\ncache_write = 2.0\n";

fn root(m: &Machine) -> PathBuf {
    m.home.path().join(".local/share/kilo")
}

fn source(core: &Aioptim) -> SourceReport {
    let mut all = core.sources().unwrap().into_iter();
    all.find(|s| s.harness == HarnessId::Kil).unwrap()
}

/// Two tasks of the archived extension, with each way to write a tool call.
fn tasks(build: impl Fn(&mut Task), check: impl Fn(&Machine, bool)) {
    for xml in [false, true] {
        let m = Machine::new();
        for id in ["t1", "t2"] {
            let mut task = Task::new(Kind::Kilo, xml, id, &m.project());
            build(&mut task);
            task.save(&extension(m.home.path(), "kilocode.kilo-code"));
        }
        check(&m, xml);
    }
}

#[test]
fn the_database_is_read_like_opencodes() {
    let m = Machine::new();
    let db = open(&root(&m).join("kilo.db"));
    for id in ["ses_a", "ses_b"] {
        let mut chat = Chat::new(id, &m.project());
        for _ in 0..3 {
            let display = json!({"lineStart": 1, "lineEnd": 90, "totalLines": 90});
            chat.read(
                "a.rs",
                json!({}),
                &output(5000),
                json!({"display": display}),
            );
            chat.bash("make e2e", 2, 90, "error: connection refused");
        }
        chat.calls(1).save_v1(&db);
    }
    let p = m.only();
    assert_eq!((p.sessions, p.harnesses), (2, vec![HarnessId::Kil]));
    assert_eq!(m.finding(RuleId::ReRead).title, "Stop re-reading a.rs");
    let retry = m.finding(RuleId::RetryLoop);
    assert_eq!(retry.title, "Fix what makes `make e2e` fail");
}

#[test]
fn every_channel_and_a_named_database_are_read() {
    let m = Machine::new();
    let named = m.home.path().join("elsewhere.db");
    // The last one is what a preview release was called before it was renamed.
    let kept = ["kilo.db", "kilo-next.db", "opencode-dev.db"].map(|name| root(&m).join(name));
    for (n, path) in kept.iter().chain([&named]).enumerate() {
        let mut chat = Chat::new(&format!("ses_{n}"), &m.project());
        chat.calls(1).save_v1(&open(path));
    }
    let vars = [("AIOPTIM_HOME", m.data.path()), ("KILO_DB", &named)]
        .map(|(k, v)| (k.to_owned(), v.display().to_string()));
    let env = Env::new(m.home.path().into(), m.home.path().join("x"), vars);
    let mut core = Aioptim::open(env).unwrap();
    core.scan(&mut |_| {}).unwrap();
    let kil = source(&core);
    assert_eq!((kil.supported, kil.sessions), (true, 4));
    assert_eq!(kil.stores, [root(&m), named]);
}

/// Kilo Code can go on with a Claude Code or Codex session, which it copies without its tokens.
#[test]
fn what_was_imported_from_another_harness_is_left_to_that_harness() {
    let m = Machine::new();
    let db = open(&root(&m).join("kilo.db"));
    let imported = |id: &str, own: usize| {
        let mut chat = Chat::new(id, &m.project());
        for _ in 0..3 {
            chat.bash("make e2e", 2, 1, "error: connection refused");
        }
        chat.untracked().prompt("go on").calls(own).save_v1(&db);
    };
    imported("ses_a", 0);
    imported("ses_b", 1);
    imported("ses_c", 1);
    db.execute_batch(
        r#"ALTER TABLE session ADD COLUMN metadata TEXT;
           UPDATE session SET metadata = '{"migrate":{"format":"claude","id":"s1"}}';"#,
    )
    .unwrap();
    assert_eq!(m.only().sessions, 2);
    assert!(m.findings(RuleId::RetryLoop).is_empty());
}

#[test]
fn a_task_counts_the_cache_apart_from_the_input() {
    let m = Machine::new();
    m.config(&format!("[prices.\"{MODEL}\"]\n{PRICES}"));
    let mut task = Task::new(Kind::Kilo, false, "t1", &m.project());
    task.call((1000, 100, 10_000, 500));
    // A response that failed has no tokens.
    task.wait(1)
        .say("api_req_started", r#"{"cancelReason":"streaming_failed"}"#);
    task.save(&extension(m.home.path(), "kilocode.kilo-code"));
    let p = m.only();
    assert_eq!(p.path, m.project().display().to_string());
    // 1,000 + 1,000 for the answer + 1,000 read + 1,000 written.
    assert_eq!(p.tokens, Some(4000));
}

#[test]
fn the_same_lines_read_again_in_a_task_are_a_re_read() {
    tasks(
        |t| {
            for _ in 0..3 {
                t.tool("read_file", json!({"path": "src/a.rs"}), &output(5000));
                // An edit in between is a reason to read again.
                t.tool("read_file", json!({"path": "b.rs"}), &output(5000));
                t.tool(
                    "write_to_file",
                    json!({"path": "b.rs", "content": "x"}),
                    "saved",
                );
            }
            t.calls(1);
        },
        |m, xml| {
            let f = m.finding(RuleId::ReRead);
            assert_eq!(f.title, "Stop re-reading src/a.rs", "xml: {xml}");
            assert_eq!(f.evidence[0].title.as_deref(), Some("please"));
        },
    );
}

#[test]
fn a_part_of_a_file_does_not_cover_the_rest() {
    tasks(
        |t| {
            let cut = format!("Showing only 500 of 900 total lines.\n{}", output(5000));
            t.tool("read_file", json!({"path": "a.rs"}), &cut);
            for _ in 0..2 {
                let lines = json!({"path": "a.rs", "start_line": "600", "end_line": "700"});
                t.tool("read_file", lines, &output(1000));
            }
            t.calls(1);
        },
        |m, xml| assert!(m.findings(RuleId::ReRead).is_empty(), "xml: {xml}"),
    );
    // The newer form names several files, each with its lines.
    let m = Machine::new();
    for id in ["t1", "t2"] {
        let mut t = Task::new(Kind::Kilo, false, id, &m.project());
        for _ in 0..3 {
            let file = json!({"path": "a.rs", "lineRanges": [{"start": 1, "end": 50}]});
            t.tool("read_file", json!({"files": [file]}), &output(2000));
            let two = json!({"files": [{"path": "b.rs"}, {"path": "c.rs"}]});
            t.tool("read_file", two, &output(2000));
        }
        t.calls(1);
        t.save(&extension(m.home.path(), "kilocode.kilo-code"));
    }
    assert_eq!(m.finding(RuleId::ReRead).title, "Stop re-reading a.rs");
}

#[test]
fn a_command_that_exits_with_an_error_in_a_task_has_failed() {
    tasks(
        |t| {
            for _ in 0..3 {
                let failed = "Command executed in terminal within working directory '/x'. \
                    Exit code: 2\nOutput:\nerror: connection refused";
                t.tool("execute_command", json!({"command": "make e2e"}), failed);
                // What the command printed is not its exit code.
                let fine = "Command executed in terminal within working directory '/x'. \
                    Exit code: 0\nOutput:\nerror: Exit code: 3";
                t.tool("execute_command", json!({"command": "make log"}), fine);
                let denied = r#"{"status":"denied","message":"The user denied this operation."}"#;
                t.tool("execute_command", json!({"command": "make x"}), denied);
                let denied = "The user denied this operation.";
                t.tool("execute_command", json!({"command": "make y"}), denied);
            }
            t.calls(1);
        },
        |m, xml| {
            let f = m.finding(RuleId::RetryLoop);
            assert_eq!(f.title, "Fix what makes `make e2e` fail", "xml: {xml}");
            assert!(f.why.contains("connection refused"), "{}", f.why);
        },
    );
}

#[test]
fn a_cache_lost_to_a_condensed_context_is_no_break() {
    let big = (0, 100, 100_000, 1000);
    let lost = (0, 100, 0, 100_000);
    tasks(
        |t| {
            t.call(big).call(lost);
        },
        |m, _| assert_eq!(m.findings(RuleId::CacheBreak).len(), 1),
    );
    tasks(
        |t| {
            t.call(big).wait(1).say("condense_context", "").call(lost);
        },
        |m, _| assert!(m.findings(RuleId::CacheBreak).is_empty()),
    );
}

#[test]
fn a_broken_task_is_reported() {
    let m = Machine::new();
    let root = extension(m.home.path(), "kilocode.kilo-code");
    Task::new(Kind::Kilo, false, "t1", &m.project())
        .calls(1)
        .save(&root);
    common::write(&root.join("tasks/t2/ui_messages.json"), "[{");
    let kil = source(&m.open());
    assert_eq!((kil.sessions, kil.stores), (1, vec![root]));
    assert_eq!(kil.problems.len(), 1, "{:?}", kil.problems);
}

#[test]
fn what_the_user_says_in_a_task_and_what_an_edit_replaces_are_read() {
    let change = |old: &str, new: &str| {
        let head = "<<<<<<< SEARCH\n:start_line:1\n-------\n";
        json!({"path": "a.rs", "diff": format!("{head}{old}\n=======\n{new}\n>>>>>>> REPLACE")})
    };
    tasks(
        |t| {
            for _ in 0..2 {
                t.tool("apply_diff", change("one", "two"), "applied");
                t.tool("apply_diff", change("two", "one"), "applied");
            }
            t.feedback("No, don't mock the postgres database in tests.")
                .calls(1);
        },
        |m, xml| {
            assert_eq!(m.findings(RuleId::EditRevert).len(), 1, "xml: {xml}");
            let f = m.finding(RuleId::RepeatedCorrection);
            assert!(
                f.title.contains("mock the postgres database"),
                "{}",
                f.title
            );
        },
    );
}
