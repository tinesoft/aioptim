//! Grok Build sessions: what each record gives the findings.

mod common;

use aioptim_core::{HarnessId, RuleId, Tier};
use common::grok::{Chat, MODEL};
use common::{output, write, Machine};
use serde_json::json;

fn twice(m: &Machine, build: impl Fn(&mut Chat)) {
    for n in [1, 2] {
        let mut c = Chat::new(n, &m.project());
        build(&mut c);
        c.save(m.home.path());
    }
}

#[test]
fn the_tokens_of_each_turn_count_once() {
    let m = Machine::new();
    m.price(MODEL);
    let mut c = Chat::new(1, &m.project());
    // A variant of a model costs what the model does.
    c.say()
        .end(MODEL)
        .prompt("more")
        .say()
        .end("grok-4.7-build");
    let dir = c.save(m.home.path());
    // Of each turn 60,000 fresh, 2,000 cached, 10,000 written and 20,000 out.
    let p = m.only();
    assert_eq!(p.path, m.project().display().to_string());
    assert_eq!((p.sessions, p.tokens), (1, Some(184_000)));
    assert_eq!(p.usd, Some(0.184));
    let grok = m.source(HarnessId::Grk);
    assert_eq!((grok.supported, grok.tier), (true, Tier::Tokens));
    // Older versions had no usage file, but the end of a turn says the same.
    std::fs::remove_file(dir.join("usage.json")).unwrap();
    assert_eq!(m.only().tokens, Some(184_000));
}

#[test]
fn a_subagent_or_a_fork_adds_no_tokens_twice() {
    let m = Machine::new();
    m.price(MODEL);
    let mut parent = Chat::new(1, &m.project());
    parent.say().end(MODEL).save(m.home.path());
    let mut child = Chat::new(2, &m.project());
    child.say().end(MODEL);
    child.summary["session_kind"] = json!("subagent");
    child.summary["parent_session_id"] = json!(parent.id);
    child.save(m.home.path());
    // The parent's turn has what its subagent used.
    let p = m.only();
    assert_eq!((p.sessions, p.tokens), (1, Some(92_000)));
    // A fork that says nothing new is no session yet.
    let mut fork = parent.fork(3);
    fork.save(m.home.path());
    assert_eq!(m.only().sessions, 1);
    fork.prompt("go on").say().end(MODEL).save(m.home.path());
    let p = m.only();
    assert_eq!((p.sessions, p.tokens), (2, Some(184_000)));
}

#[test]
fn reading_the_same_lines_again_is_a_re_read() {
    let m = Machine::new();
    twice(&m, |c| {
        let file = m.project().join("src/a.rs");
        c.read(json!({"target_file": file}), &output(5000));
        let part = json!({"target_file": "src/a.rs", "offset": 10, "limit": 30});
        c.read(part, &output(1000));
        let part = json!({"target_file": file, "offset": 0, "limit": 10});
        c.read(part, &output(1000));
        c.say().end(MODEL);
    });
    let f = m.finding(RuleId::ReRead);
    assert_eq!(f.title, "Stop re-reading src/a.rs");
    assert_eq!(f.evidence[0].label, "read 3×");
    assert!(f.evidence[0].title.as_ref().unwrap().starts_with("Talk "));
}

#[test]
fn other_lines_an_edit_or_a_compaction_make_no_re_read() {
    let m = Machine::new();
    twice(&m, |c| {
        for from in [1, 51, 101] {
            let part = json!({"target_file": "a.rs", "offset": from, "limit": 50});
            c.read(part, &output(1000));
            // Which lines the last 50 are isn't known.
            c.read(json!({"target_file": "d.rs", "offset": -50}), &output(1000));
            c.read(json!({"target_file": "b.rs"}), &output(1000));
            let edit = json!({"file_path": "b.rs", "old_string": "a", "new_string": "b"});
            let done = json!({"type": "SearchReplace", "EditsApplied": {}});
            c.tool("search_replace", edit, done);
            c.read(json!({"target_file": "c.rs"}), &output(1000));
            c.update("auto_compact_completed", json!({}));
        }
        c.say().end(MODEL);
    });
    assert!(m.findings(RuleId::ReRead).is_empty());
}

#[test]
fn a_command_that_keeps_failing_is_a_retry_loop() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..3 {
            c.shell("make e2e", 2, "error: connection refused");
        }
        c.say().end(MODEL);
    });
    let f = m.finding(RuleId::RetryLoop);
    assert_eq!(f.title, "Fix what makes `make e2e` fail");
    assert!(f.why.contains("connection refused"), "{}", f.why);
}

#[test]
fn a_refused_command_or_one_the_user_ran_is_no_loop() {
    let m = Machine::new();
    twice(&m, |c| {
        for n in 0..3 {
            c.say();
            let id = format!("no-{n}");
            let ask =
                json!({"toolCallId": id, "title": "bash", "rawInput": {"command": "make all"}});
            c.update("tool_call", ask);
            let no = json!({"tool_name": "bash", "tool_call_id": id, "duration_ms": 0,
                "outcome": "permission_rejected"});
            c.event("tool_completed", no);
            let result = json!({"toolCallId": id, "status": "failed",
                "rawOutput": {"error": "tool_execution_failed", "message": "error: denied"}});
            c.update("tool_call_update", result);
            // With `!`, in the user's own prompt.
            let id = format!("bash-mode-{n}");
            let ask = json!({"toolCallId": id, "title": "bash", "rawInput": {"command": "make x"}});
            c.update("tool_call", ask);
            c.update(
                "tool_call_update",
                json!({"toolCallId": id, "status": "failed"}),
            );
        }
        c.say().end(MODEL);
    });
    assert!(m.findings(RuleId::RetryLoop).is_empty());
}

#[test]
fn a_command_is_timed_without_the_wait_for_permission() {
    let m = Machine::new();
    for n in 1..=5 {
        let mut c = Chat::new(n, &m.project());
        let done = json!({"type": "Bash", "exit_code": 0, "output_for_prompt": "ok"});
        for _ in 0..3 {
            let run = ("bash", json!({"command": "cargo test"}));
            c.tool_after(run, (0, 100_000), done.clone());
            let run = ("bash", json!({"command": "git status"}));
            c.tool_after(run, (60_000, 1000), done.clone());
            let run = json!({"command": "npm run dev", "is_background": true});
            c.tool_after(("bash", run), (0, 100_000), done.clone());
        }
        c.say().end(MODEL).save(m.home.path());
    }
    let f = m.finding(RuleId::SlowCommand);
    assert_eq!(f.evidence[0].label, "ran 3×, 100s each");
    let f = m.finding(RuleId::ApprovalWait);
    assert_eq!(f.evidence[0].label, "waited 3×, 180s in all");
}

#[test]
fn a_long_file_an_empty_search_and_undone_edits_are_seen() {
    let m = Machine::new();
    twice(&m, |c| {
        let long = json!({"type": "ReadFile",
            "FileContent": {"content": output(9000), "total_lines": 2000}});
        c.tool("read_file", json!({"target_file": "long.rs"}), long);
        for _ in 0..5 {
            let none = json!({"type": "GrepSearch", "match_count": 0, "stdout": [], "stderr": []});
            c.tool("grep", json!({"pattern": "x"}), none);
        }
        for (old, new) in [
            ("one", "two"),
            ("two", "one"),
            ("one", "two"),
            ("two", "one"),
        ] {
            let edit = json!({"file_path": "a.rs", "old_string": old, "new_string": new});
            let done = json!({"type": "SearchReplace", "EditsApplied": {}});
            c.tool("search_replace", edit, done);
        }
        c.say().end(MODEL);
    });
    assert_eq!(m.finding(RuleId::WholeRead).evidence[0].label, "2000 lines");
    let f = m.finding(RuleId::EmptySearch);
    assert_eq!(f.evidence[0].label, "5 found nothing");
    assert_eq!(m.finding(RuleId::EditRevert).evidence[0].label, "2 reverts");
}

#[test]
fn an_mcp_tool_called_through_another_keeps_its_name() {
    let m = Machine::new();
    twice(&m, |c| {
        let input = json!({"tool_name": "docs__get", "tool_input": {}});
        c.say();
        c.update(
            "tool_call",
            json!({"toolCallId": "m", "title": "use_tool", "rawInput": input}),
        );
        let text = json!([{"type": "content",
            "content": {"type": "text", "text": output(12_000)}}]);
        c.update(
            "tool_call_update",
            json!({"toolCallId": "m", "status": "completed", "content": text}),
        );
        c.say().end(MODEL);
    });
    let f = m.finding(RuleId::BigOutput);
    assert_eq!(f.title, "Shorten the output of `mcp__docs__get`");
}

#[test]
fn a_prompt_in_pieces_is_one_and_what_grok_adds_is_none() {
    let m = Machine::new();
    twice(&m, |c| {
        c.say();
        for text in ["No, use tabs ", "instead of spaces"] {
            let chunk = json!({"content": {"type": "text", "text": text},
                "_meta": {"promptIndex": 9}});
            c.update("user_message_chunk", chunk);
        }
        c.say();
        c.prompt("<system-reminder>\nNever use pnpm instead of npm\n</system-reminder>");
        c.say().end(MODEL);
    });
    let f = m.findings(RuleId::RepeatedCorrection);
    assert_eq!(f.len(), 1, "{f:#?}");
    let said = format!("{:?}", f[0]);
    assert!(said.contains("use tabs instead of spaces"), "{said}");
}

#[test]
fn a_bad_record_is_counted_and_a_session_without_a_usage_file_is_read() {
    let m = Machine::new();
    let mut c = Chat::new(1, &m.project());
    c.say().save(m.home.path());
    let path = c.dir(m.home.path()).join("updates.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    write(&path, &format!("not json\n{text}"));
    // Grok's own index of all sessions.
    write(
        &m.home.path().join(".grok/sessions/session_search.sqlite"),
        "",
    );
    let grok = m.source(HarnessId::Grk);
    assert_eq!((grok.sessions, grok.problems.len()), (1, 1));
    assert!(grok.problems[0].starts_with("1 unreadable record (line 1"));
}
