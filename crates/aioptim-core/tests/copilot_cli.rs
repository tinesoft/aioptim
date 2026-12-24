//! Copilot CLI sessions: what each event gives the findings.

mod common;

use aioptim_core::{Aioptim, HarnessId, RuleId, SourceReport};
use common::copilot_cli::{lines, Chat, MODEL};
use common::{output, write, Machine};
use serde_json::{json, Value};

fn source(core: &Aioptim) -> SourceReport {
    let mut all = core.sources().unwrap().into_iter();
    all.find(|s| s.harness == HarnessId::Cpc).unwrap()
}

/// Two sessions built the same way.
fn chats(build: impl Fn(&Machine, &mut Chat)) -> Machine {
    let m = Machine::new();
    for id in ["a", "b"] {
        let mut c = Chat::new(id, &m.project());
        build(&m, &mut c);
        c.save(m.home.path());
    }
    m
}

fn priced() -> Machine {
    let m = Machine::new();
    m.config(&format!(
        "[prices.\"{MODEL}\"]\ninput = 1.0\noutput = 10.0\ncache_read = 0.1\ncache_write = 2.0\n"
    ));
    m
}

/// `(input with the cached tokens in it, cache reads, cache writes, output)`
fn used((input, read, write, output): (u64, u64, u64, u64)) -> Value {
    json!({"inputTokens": input, "cacheReadTokens": read, "cacheWriteTokens": write,
        "outputTokens": output})
}

fn shutdown(c: &mut Chat, sum: (u64, u64, u64, u64)) {
    let metrics = json!({"claude-opus-5.6": {"requests": {"count": 1}, "usage": used(sum)}});
    c.event(
        "session.shutdown",
        json!({"shutdownType": "routine", "modelMetrics": metrics}),
    );
}

#[test]
fn tokens_come_from_the_record_of_each_call() {
    let m = priced();
    let mut c = Chat::new("a", &m.project());
    let at = c.events.len();
    let id = c.respond(json!([]));
    // The record comes first, and a title has one without a message.
    for (id, sum) in [
        (id.as_str(), (11_500, 10_000, 500, 100)),
        ("title", (100, 0, 0, 0)),
    ] {
        let mut record = used(sum);
        record["apiCallId"] = json!(id);
        record["model"] = json!("claude-opus-5.6");
        c.event("session.usage_record", json!({"usage": record}));
        let record = c.events.pop().unwrap();
        c.events.insert(at, record);
    }
    // The sums hold the same tokens again.
    shutdown(&mut c, (11_600, 10_000, 500, 100));
    c.save(m.home.path());
    let p = m.only();
    assert_eq!(p.path, m.project().display().to_string());
    assert_eq!((p.sessions, p.tokens), (1, Some(4_000 + 100)));
}

#[test]
fn an_older_session_has_the_sums_it_ended_with() {
    let m = priced();
    let mut c = Chat::new("a", &m.project());
    shutdown(c.say(), (1_000, 0, 0, 0));
    // Resumed: the sum goes on.
    shutdown(c.prompt("go on").say(), (3_000, 0, 0, 100));
    // It began again after a compaction.
    shutdown(c.prompt("go on").say(), (500, 0, 0, 0));
    c.save(m.home.path());
    assert_eq!(m.only().tokens, Some(3_000 + 1_000 + 500));
}

#[test]
fn a_session_that_never_ended_has_no_tokens() {
    let m = chats(|_, c| {
        c.say();
    });
    assert_eq!((m.only().sessions, m.only().tokens), (2, None));
}

#[test]
fn a_file_read_again_is_a_re_read() {
    let m = chats(|m, c| {
        for _ in 0..3 {
            c.read(&m.project().join("src/a.rs"), &output(5000));
        }
        c.say();
    });
    let f = m.finding(RuleId::ReRead);
    assert_eq!(f.title, "Stop re-reading src/a.rs");
    assert_eq!(f.evidence.len(), 2);
    assert!(f.evidence[0].title.as_ref().unwrap().starts_with("Chat "));
}

#[test]
fn other_lines_and_a_summary_are_no_re_read() {
    let parts = chats(|m, c| {
        for range in [[1, 100], [101, 200], [201, -1]] {
            let args = json!({"path": m.project().join("a.rs"), "view_range": range});
            let id = c.ask("view", args);
            c.answer(&id, &output(5000), json!({}));
        }
        c.say();
    });
    assert!(parts.findings(RuleId::ReRead).is_empty());
    let read = |success: bool| {
        chats(|m, c| {
            for _ in 0..3 {
                c.read(&m.project().join("a.rs"), &output(5000));
                c.event("session.compaction_complete", json!({"success": success}));
            }
            c.say();
        })
    };
    assert!(read(true).findings(RuleId::ReRead).is_empty());
    assert_eq!(read(false).findings(RuleId::ReRead).len(), 1);
}

#[test]
fn a_command_that_exits_with_an_error_has_failed() {
    let m = chats(|_, c| {
        for _ in 0..3 {
            c.shell("make e2e", 2, 1, "error: connection refused");
            let id = c.ask("bash", json!({"command": "make x"}));
            c.permission(&id, "denied-interactively-by-user", 5);
            let error = json!({"success": false, "error": {"message": "no", "code": "denied"}});
            c.answer(&id, "", error);
        }
        c.say();
    });
    let f = m.finding(RuleId::RetryLoop);
    assert_eq!(f.title, "Fix what makes `make e2e` fail");
    assert!(f.why.contains("connection refused"), "{}", f.why);
    assert!(!f.why.contains("exited with"), "{}", f.why);
}

#[test]
fn the_wait_for_the_user_is_not_the_time_of_the_command() {
    let run = |seconds| {
        chats(|_, c| {
            for _ in 0..3 {
                c.shell("make e2e", 0, seconds, "ok");
            }
            c.say();
        })
    };
    assert!(run(30).findings(RuleId::SlowCommand).is_empty());
    assert_eq!(run(90).findings(RuleId::SlowCommand).len(), 1);

    let m = Machine::new();
    for n in 1..=5 {
        let mut c = Chat::new(&n.to_string(), &m.project());
        c.shell("git status", 0, 1, "clean")
            .say()
            .save(m.home.path());
    }
    let f = m.finding(RuleId::ApprovalWait);
    assert_eq!(f.evidence[0].label, "waited 1×, 60s in all");
}

#[test]
fn edits_taken_back_and_searches_that_find_nothing_are_seen() {
    let m = chats(|m, c| {
        for n in 0..5 {
            let id = c.ask("glob", json!({"pattern": format!("Invoice{n}*")}));
            c.answer(&id, "No files matched the pattern.", json!({}));
        }
        let file = m.project().join("a.rs");
        for (old, new) in [
            ("one", "two"),
            ("two", "one"),
            ("one", "two"),
            ("two", "one"),
        ] {
            let id = c.ask(
                "edit",
                json!({"path": file, "old_str": old, "new_str": new}),
            );
            let edits = json!({"fileEdits": [{"path": file, "kind": "edit"}]});
            c.answer(&id, "ok", edits);
        }
        c.say();
    });
    assert_eq!(m.findings(RuleId::EditRevert).len(), 1);
    assert_eq!(m.findings(RuleId::EmptySearch).len(), 1);
}

#[test]
fn only_what_the_user_typed_counts_as_said() {
    let m = chats(|_, c| {
        c.say()
            .prompt("No, don't mock the postgres database in tests.");
        for more in [
            json!({"source": "skill-deploy"}),
            json!({"agentAuthored": true}),
            json!({"isAutopilotContinuation": true}),
        ] {
            let mut data = json!({"content": "Don't touch the terraform state of staging."});
            for (key, value) in more.as_object().unwrap() {
                data[key] = value.clone();
            }
            c.say().event("user.message", data);
        }
        c.say();
    });
    let f = m.finding(RuleId::RepeatedCorrection);
    assert!(
        f.title.contains("mock the postgres database"),
        "{}",
        f.title
    );
}

#[test]
fn a_command_the_user_ran_is_not_the_models() {
    let m = chats(|_, c| {
        for n in 0..3 {
            let id = format!("user-{n}");
            let args = json!({"command": "make e2e"});
            let asked = json!({"toolCallId": id, "toolName": "bash", "arguments": args});
            c.event("tool.user_requested", asked.clone());
            c.event("tool.execution_start", asked);
            c.answer(&id, "error", json!({"shellExecution": {"exitCode": 1}}));
        }
        c.say();
    });
    assert!(m.findings(RuleId::RetryLoop).is_empty());
}

/// A subagent writes in the log of its parent.
#[test]
fn a_subagent_is_a_session_of_its_parent() {
    let m = chats(|_, c| {
        let id = c.ask("task", json!({"agent_type": "explore", "prompt": "look"}));
        let started = json!({"toolCallId": id, "agentName": "explore"});
        c.event("subagent.started", started);
        c.agent = Some("agent-1".to_owned());
        for _ in 0..3 {
            c.shell("make e2e", 2, 1, "error: connection refused");
        }
        c.agent = None;
        c.answer(&id, "found", json!({})).say();
    });
    assert_eq!(m.only().sessions, 2);
    assert_eq!(m.findings(RuleId::RetryLoop).len(), 1);
}

#[test]
fn a_long_log_goes_on_in_a_new_file() {
    let m = chats(|m, c| {
        for _ in 0..3 {
            c.read(&m.project().join("a.rs"), &output(5000));
        }
        c.say();
    });
    let store = m.home.path().join(".copilot/session-state");
    for id in ["a", "b"] {
        let path = store.join(id).join("events.jsonl");
        let text = std::fs::read_to_string(&path).unwrap();
        let events = text.lines().map(|l| serde_json::from_str(l).unwrap());
        let events: Vec<Value> = events.collect();
        let (old, new) = events.split_at(events.len() - 4);
        write(&store.join(id).join("events.1.jsonl"), &lines(old));
        let link =
            json!({"type": "session.journal_link", "data": {"previousFile": "events.1.jsonl"}});
        // What the new log needs of the old one is there again.
        let copies = old.iter().cloned().map(|mut e| {
            e["checkpoint"] = json!(true);
            e
        });
        let head: Vec<Value> = [link].into_iter().chain(copies).collect();
        write(&path, &format!("{}{}", lines(&head), lines(new)));
    }
    let f = m.finding(RuleId::ReRead);
    assert_eq!(f.evidence[0].label, "read 3×");
}

#[test]
fn what_cannot_be_read_is_reported() {
    let m = Machine::new();
    let mut c = Chat::new("a", &m.project());
    let path = c.say().save(m.home.path());
    let text = std::fs::read_to_string(&path).unwrap();
    // The last line is still being written.
    write(&path, &format!("{text}{{\"id\":\"x"));
    let cpc = source(&m.open());
    assert_eq!((cpc.sessions, cpc.problems.len()), (1, 0));
    write(&path, &format!("{{\n{text}"));
    let cpc = source(&m.open());
    assert_eq!(
        (cpc.sessions, cpc.problems.len()),
        (1, 1),
        "{:?}",
        cpc.problems
    );
}
