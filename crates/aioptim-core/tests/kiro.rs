//! Kiro sessions, in each of its stores: what each record gives the findings.

mod common;

use aioptim_core::{HarnessId, RuleId, Tier};
use common::kiro::{database, Chat, Classic, Row};
use common::{output, Machine};
use serde_json::json;

fn twice(m: &Machine, build: impl Fn(&mut Chat)) {
    for n in [1, 2] {
        let mut c = Chat::new(n, &m.project());
        build(&mut c);
        c.save(m.home.path());
    }
}

#[test]
fn reading_the_same_file_again_is_a_re_read() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..3 {
            let file = m.project().join("src/a.rs");
            c.tool("readFile", json!({"path": file}), &output(5000), true);
            // An edit in between is a reason to read again.
            c.tool("read", json!({"path": "b.rs"}), &output(5000), true);
            let edit = json!({"path": "b.rs", "oldStr": "a", "newStr": "b"});
            c.tool("strReplace", edit, "Replaced", true);
        }
        c.say();
    });
    let p = m.only();
    assert_eq!(p.path, m.project().display().to_string());
    // Kiro counts credits, not tokens.
    assert_eq!((p.sessions, p.tokens), (2, None));
    let f = m.finding(RuleId::ReRead);
    assert_eq!(f.title, "Stop re-reading src/a.rs");
    assert_eq!(f.evidence[0].label, "read 3×");
    assert!(f.evidence[0].title.as_ref().unwrap().starts_with("Talk "));
    let kiro = m.source(HarnessId::Kir);
    assert_eq!((kiro.supported, kiro.tier), (true, Tier::Behaviour));
}

#[test]
fn a_command_that_keeps_failing_is_a_retry_loop() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..3 {
            let run = json!({"command": "make e2e"});
            c.tool("executeBash", run, "error: connection refused", false);
            // The user said no: running it again is no retry.
            let run = json!({"command": "make all"});
            let no = "Tool use was denied by the user.";
            c.tool("executeBash", run, no, false);
        }
        c.say();
    });
    let f = m.finding(RuleId::RetryLoop);
    assert_eq!(f.title, "Fix what makes `make e2e` fail");
    assert!(f.why.contains("connection refused"), "{}", f.why);
}

#[test]
fn undone_edits_and_mcp_tools_are_seen() {
    let m = Machine::new();
    twice(&m, |c| {
        for (old, new) in [
            ("one", "two"),
            ("two", "one"),
            ("one", "two"),
            ("two", "one"),
        ] {
            let edit = json!({"path": "a.rs", "oldStr": old, "newStr": new});
            c.tool("strReplace", edit, "done", true);
        }
        c.tool("mcp_docs_get", json!({}), &output(12_000), true);
        c.say();
    });
    assert_eq!(m.finding(RuleId::EditRevert).evidence[0].label, "2 reverts");
    let f = m.finding(RuleId::BigOutput);
    assert_eq!(f.title, "Shorten the output of `mcp_docs_get`");
}

#[test]
fn a_subagent_counts_with_its_parent() {
    let m = Machine::new();
    for n in [1, 2] {
        let mut parent = Chat::new(n, &m.project());
        let id = format!("child-{n}");
        parent.record(json!({"type": "sub_agent_start", "subSessionId": id,
            "subAgentName": "coder", "prompt": "look"}));
        parent.record(json!({"type": "sub_agent_complete", "subSessionId": id,
            "status": "success", "response": "done"}));
        parent.say().save(m.home.path());
        let mut child = Chat::new(n + 2, &m.project());
        child.id = id;
        for _ in 0..3 {
            child.tool("read", json!({"path": "a.rs"}), &output(5000), true);
        }
        child.say().save_under(&parent, m.home.path());
    }
    let p = m.only();
    assert_eq!(p.sessions, 2);
    // What the subagents did is found too.
    assert_eq!(m.finding(RuleId::ReRead).evidence.len(), 2);
}

#[test]
fn version_2_of_the_command_line_is_read_from_its_files() {
    let m = Machine::new();
    for id in ["a", "b"] {
        let mut c = Classic::new(id, &m.project());
        for _ in 0..3 {
            let text = json!({"kind": "text", "data": output(5000)});
            let read = |op| json!({"operations": [op]});
            c.tool(
                "read",
                read(json!({"path": "a.rs"})),
                text.clone(),
                "success",
            );
            // Other lines each time.
            let from = 100 * c.count();
            let part = json!({"path": "b.rs", "offset": from, "limit": 50});
            c.tool("read", read(part), text, "success");
            let result = json!({"kind": "json", "data": {"exit_status": "exit status: 2",
                "stdout": "", "stderr": "error: connection refused"}});
            c.tool("shell", json!({"command": "make e2e"}), result, "success");
        }
        c.save(m.home.path());
    }
    let p = m.only();
    assert_eq!(p.path, m.project().display().to_string());
    assert_eq!(m.finding(RuleId::ReRead).title, "Stop re-reading a.rs");
    let f = m.finding(RuleId::RetryLoop);
    assert!(f.why.contains("connection refused"), "{}", f.why);
}

#[test]
fn a_cleared_context_makes_no_re_read() {
    let m = Machine::new();
    for id in ["a", "b"] {
        let mut c = Classic::new(id, &m.project());
        for _ in 0..3 {
            let text = json!({"kind": "text", "data": output(5000)});
            let input = json!({"operations": [{"path": "a.rs"}]});
            c.tool("read", input, text, "success");
            c.record("Clear", json!({}));
        }
        c.save(m.home.path());
    }
    assert_eq!(m.only().sessions, 2);
    assert!(m.findings(RuleId::ReRead).is_empty());
}

#[test]
fn both_tables_of_the_database_are_read() {
    let m = Machine::new();
    let db = database(m.home.path());
    for id in ["a", "b"] {
        let mut c = Row::new(id, &m.project());
        for n in 0..3 {
            let text = json!({"Text": output(5000)});
            let read = |op| json!({"operations": [op]});
            let whole = read(json!({"mode": "Line", "path": "a.rs"}));
            c.tool("fs_read", whole, text.clone(), "Success");
            let part = json!({"mode": "Line", "path": "b.rs", "start_line": 1 + 100 * n,
                "end_line": 50 + 100 * n});
            c.tool("fs_read", read(part), text.clone(), "Success");
            // The end of a file: which lines those are isn't known.
            let tail = json!({"mode": "Line", "path": "c.rs", "start_line": -50});
            c.tool("fs_read", read(tail), text, "Success");
            let result = json!({"Json": {"exit_status": "2", "stdout": "",
                "stderr": "error: connection refused"}});
            let run = json!({"command": "make e2e"});
            c.tool("execute_bash", run, result, "Success");
        }
        for _ in 0..5 {
            let search = json!({"mode": "Search", "path": "a.rs", "pattern": "x"});
            let search = json!({"operations": [search]});
            c.tool("fs_read", search, json!({"Text": "[]"}), "Success");
        }
        c.say();
        if id == "a" {
            c.save(&db);
        } else {
            c.save_v1(&db);
        }
    }
    assert_eq!(m.only().sessions, 2);
    assert_eq!(m.finding(RuleId::ReRead).title, "Stop re-reading a.rs");
    let f = m.finding(RuleId::RetryLoop);
    assert_eq!(f.title, "Fix what makes `make e2e` fail");
    let f = m.finding(RuleId::EmptySearch);
    assert_eq!(f.evidence[0].label, "5 found nothing");
}

#[test]
fn a_session_in_two_stores_counts_once() {
    let m = Machine::new();
    Classic::new("a", &m.project())
        .tool(
            "ls",
            json!({}),
            json!({"kind": "text", "data": ""}),
            "success",
        )
        .save(m.home.path());
    Row::new("a", &m.project())
        .say()
        .save(&database(m.home.path()));
    let kiro = m.source(HarnessId::Kir);
    assert_eq!((kiro.sessions, kiro.problems.len()), (1, 0));
}

#[test]
fn a_bad_record_is_counted_and_the_rest_is_read() {
    let m = Machine::new();
    let path = Chat::new(1, &m.project()).say().save(m.home.path());
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("not json\n{text}")).unwrap();
    let kiro = m.source(HarnessId::Kir);
    assert_eq!(kiro.sessions, 1);
    assert!(kiro.problems[0].starts_with("1 unreadable record (line 1"));
}
