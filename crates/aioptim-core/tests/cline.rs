//! Cline's stores: the sessions of its CLI and newer extension, and the task folders of the older one.

mod common;

use std::path::PathBuf;

use aioptim_core::{Aioptim, Env, HarnessId, RuleId, SourceReport};
use common::cline::Talk;
use common::opencode::MODEL;
use common::task::{extension, Kind, Task};
use common::{output, write, Machine};
use serde_json::json;

const PRICES: &str = "input = 1.0\noutput = 10.0\ncache_read = 0.1\ncache_write = 2.0\n";

fn data(m: &Machine) -> PathBuf {
    m.home.path().join(".cline/data")
}

fn source(core: &Aioptim) -> SourceReport {
    let mut all = core.sources().unwrap().into_iter();
    all.find(|s| s.harness == HarnessId::Cln).unwrap()
}

/// Two sessions built the same way.
fn sessions(build: impl Fn(&mut Talk)) -> Machine {
    let m = Machine::new();
    for id in ["s1", "s2"] {
        let mut talk = Talk::new(id, &m.project());
        build(&mut talk);
        talk.save(&data(&m));
    }
    m
}

/// Two older tasks, with each way to write a tool call.
fn tasks(build: impl Fn(&mut Task), check: impl Fn(&Machine, bool)) {
    for xml in [false, true] {
        let m = Machine::new();
        for id in ["t1", "t2"] {
            let mut task = Task::new(Kind::Cline, xml, id, &m.project());
            build(&mut task);
            task.save(&extension(m.home.path(), "saoudrizwan.claude-dev"));
        }
        check(&m, xml);
    }
}

#[test]
fn a_session_counts_the_cache_apart_from_the_input() {
    let m = Machine::new();
    m.config(&format!("[prices.\"{MODEL}\"]\n{PRICES}"));
    let mut talk = Talk::new("s1", &m.project());
    talk.call((1000, 100, 10_000, 500)).save(&data(&m));
    let p = m.only();
    assert_eq!(p.path, m.project().display().to_string());
    // 1,000 + 1,000 for the answer + 1,000 read + 1,000 written.
    assert_eq!((p.sessions, p.tokens), (1, Some(4000)));
}

#[test]
fn each_file_of_a_read_has_its_own_result() {
    let long = output(5000);
    let m = sessions(|t| {
        for _ in 0..3 {
            let files = json!([{"path": "a.rs"}, {"path": "b.rs", "start_line": 5, "end_line": 9}]);
            t.read(files, &[&long, "short"]);
        }
        t.calls(1);
    });
    let f = m.finding(RuleId::ReRead);
    assert_eq!(f.title, "Stop re-reading a.rs");
    assert_eq!(f.evidence[0].label, "read 3×");
    assert_eq!(f.evidence[0].title.as_deref(), Some("please"));
}

#[test]
fn a_read_that_was_cut_does_not_cover_the_rest_of_the_file() {
    let cut = format!(
        "{}\n[Showing lines 1-500 of 900. Use start_line/end_line to read other sections.]",
        output(5000)
    );
    let m = sessions(|t| {
        t.read(json!([{"path": "a.rs"}]), &[&cut]);
        for _ in 0..2 {
            let part = json!([{"path": "a.rs", "start_line": 600, "end_line": 700}]);
            t.read(part, &[&output(1000)]);
        }
        // An edit in between is a reason to read again.
        for _ in 0..3 {
            t.read(json!([{"path": "b.rs"}]), &[&output(5000)]);
            t.tool(
                "editor",
                json!({"path": "b.rs", "new_text": "x"}),
                10,
                json!("ok"),
            );
            t.read(json!([{"path": "c.rs"}]), &[&output(5000)]);
            let patch = "*** Begin Patch\n*** Update File: c.rs\n+x\n*** End Patch";
            t.tool("apply_patch", json!({"input": patch}), 10, json!("ok"));
        }
        t.calls(1);
    });
    assert!(m.findings(RuleId::ReRead).is_empty());
}

#[test]
fn a_command_that_exits_with_an_error_has_failed() {
    let m = sessions(|t| {
        for _ in 0..3 {
            t.run(("make e2e", 2, 100, "error: connection refused"));
            t.run(("cargo test", 0, 90_000, "ok"));
            let refused =
                "No. -- NOT a tool or system failure. Clarify with user before proceeding.";
            let ask = json!({"commands": ["make x"]});
            t.tool("run_commands", ask, 10, json!({"error": refused}));
        }
        t.calls(1);
    });
    let f = m.finding(RuleId::RetryLoop);
    assert_eq!(f.title, "Fix what makes `make e2e` fail");
    assert!(f.why.contains("connection refused"), "{}", f.why);
    // The time of a result can include the wait for the user to allow it.
    assert!(m.findings(RuleId::SlowCommand).is_empty());
}

/// A compaction removes messages with their tokens, and keeps the sum.
#[test]
fn a_compaction_keeps_the_tokens_it_removed() {
    let m = Machine::new();
    m.config(&format!("[prices.\"{MODEL}\"]\n{PRICES}"));
    let mut talk = Talk::new("s1", &m.project());
    talk.messages[0]["metadata"] = json!({"kind": "compaction", "usageBefore": {
        "inputTokens": 11_500, "outputTokens": 100, "cacheReadTokens": 10_000, "cacheWriteTokens": 500}});
    talk.call((1000, 0, 0, 0)).save(&data(&m));
    assert_eq!(m.only().tokens, Some(4000 + 1000));
}

#[test]
fn a_subagent_counts_with_its_parent_and_an_import_is_skipped() {
    let m = Machine::new();
    Talk::new("s1", &m.project()).calls(1).save(&data(&m));
    let one = m.only().tokens.unwrap();
    let mut agent = Talk::new("agent_1", &m.project());
    agent.calls(1);
    agent.save_as(&data(&m).join("sessions/s1/agent_1.messages.json"));
    let mut import = Talk::new("s3", &m.project());
    import.metadata = json!({"importedFrom": "claude-code"});
    import.calls(1).save(&data(&m));
    let p = m.only();
    assert_eq!((p.sessions, p.tokens), (1, Some(2 * one)));
}

#[test]
fn a_fork_counts_the_copied_tokens_once() {
    let m = Machine::new();
    let mut talk = Talk::new("s1", &m.project());
    talk.calls(3).save(&data(&m));
    let alone = m.only().tokens.unwrap();
    talk.id = "s2".to_owned();
    talk.calls(1).save(&data(&m));
    let p = m.only();
    assert_eq!((p.sessions, p.tokens), (2, Some(alone / 3 * 4)));
}

#[test]
fn an_older_task_does_not_count_the_cache_in_its_input() {
    let m = Machine::new();
    m.config(&format!("[prices.\"{MODEL}\"]\n{PRICES}"));
    let mut task = Task::new(Kind::Cline, false, "t1", &m.project());
    task.call((1000, 100, 10_000, 500));
    // A subagent only leaves the sum of its calls.
    task.say("subagent_usage", r#"{"tokensIn":500,"tokensOut":0}"#);
    task.save(&extension(m.home.path(), "saoudrizwan.claude-dev"));
    assert_eq!(m.only().tokens, Some(4500));
}

#[test]
fn an_older_task_shows_re_reads_and_failures() {
    tasks(
        |t| {
            let cut = format!(
                "(Showing lines 1-500 of 900 total. Use start_line=501)\n{}",
                output(5000)
            );
            t.tool("read_file", json!({"path": "b.rs"}), &cut);
            for _ in 0..3 {
                t.tool("read_file", json!({"path": "a.rs"}), &output(5000));
                let lines = json!({"path": "b.rs", "start_line": "501", "end_line": "900"});
                t.tool("read_file", lines, &output(500));
                let failed = "Command failed with exit code 2.\nOutput:\nerror: connection refused";
                t.tool("execute_command", json!({"command": "make e2e"}), failed);
                let fine = "Command executed successfully (exit code 0).\nOutput:\nerror: no";
                t.tool("execute_command", json!({"command": "make log"}), fine);
            }
            t.calls(1);
        },
        |m, xml| {
            let titles =
                |rule| -> Vec<String> { m.findings(rule).into_iter().map(|f| f.title).collect() };
            let read: Vec<String> = titles(RuleId::ReRead);
            assert!(
                read.contains(&"Stop re-reading a.rs".to_owned()),
                "xml: {xml}: {read:?}"
            );
            assert_eq!(
                titles(RuleId::RetryLoop),
                ["Fix what makes `make e2e` fail"]
            );
        },
    );
}

#[test]
fn a_task_known_to_two_places_counts_once() {
    let m = Machine::new();
    let mut task = Task::new(Kind::Cline, false, "t1", &m.project());
    task.calls(1);
    task.save(&extension(m.home.path(), "saoudrizwan.claude-dev"));
    let once = m.only().tokens;
    task.save(&data(&m));
    let p = m.only();
    assert_eq!((p.sessions, p.tokens), (1, once));
}

#[test]
fn a_folder_named_in_the_environment_is_read_and_damage_is_reported() {
    let m = Machine::new();
    let elsewhere = m.home.path().join("elsewhere");
    Talk::new("s1", &m.project()).calls(1).save(&elsewhere);
    write(&elsewhere.join("sessions/s2/s2.messages.json"), "{no");
    let vars = [
        ("AIOPTIM_HOME", m.data.path()),
        ("CLINE_DATA_DIR", &elsewhere),
    ]
    .map(|(k, v)| (k.to_owned(), v.display().to_string()));
    let env = Env::new(m.home.path().into(), m.home.path().join("x"), vars);
    let mut core = Aioptim::open(env).unwrap();
    core.scan(&mut |_| {}).unwrap();
    let cln = source(&core);
    assert_eq!((cln.supported, cln.sessions), (true, 1));
    assert_eq!(cln.stores, [elsewhere.join("sessions")]);
    assert_eq!(cln.problems.len(), 1, "{:?}", cln.problems);
}

#[test]
fn what_the_user_says_and_what_an_edit_replaces_are_read() {
    let change = |old: &str, new: &str| json!({"path": "a.rs", "old_text": old, "new_text": new});
    let m = sessions(|t| {
        for n in 0..5 {
            let none = format!("No results found for pattern: Invoice{n}\nSearched 3 files.");
            let none = json!([{"query": "x", "result": none, "success": true}]);
            t.tool(
                "search_codebase",
                json!({"queries": [format!("Invoice{n}")]}),
                10,
                none,
            );
        }
        for _ in 0..2 {
            t.tool("editor", change("one", "two"), 10, json!("ok"));
            t.tool("editor", change("two", "one"), 10, json!("ok"));
        }
        let said = "No, don't mock the postgres database in tests.";
        let said = format!("<user_input mode=\"act\">{said}</user_input>");
        t.message("user", json!([{"type": "text", "text": said}]));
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

#[test]
fn an_older_task_shows_what_an_edit_replaced() {
    let change = |old: &str, new: &str| {
        let diff = format!("------- SEARCH\n{old}\n=======\n{new}\n+++++++ REPLACE");
        json!({"path": "a.rs", "diff": diff})
    };
    tasks(
        |t| {
            for _ in 0..2 {
                t.tool("replace_in_file", change("one", "two"), "saved");
                t.tool("replace_in_file", change("two", "one"), "saved");
            }
            t.calls(1);
        },
        |m, xml| assert_eq!(m.findings(RuleId::EditRevert).len(), 1, "xml: {xml}"),
    );
}
