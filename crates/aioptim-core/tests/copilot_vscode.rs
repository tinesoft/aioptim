//! Copilot sessions in VS Code: what each field gives the findings.

mod common;

use aioptim_core::{Aioptim, HarnessId, RuleId, SourceReport};
use common::copilot_vscode::{user, Chat, MODEL};
use common::{output, write, Machine, Transcript};
use serde_json::{json, Value};

fn source(core: &Aioptim) -> SourceReport {
    let mut all = core.sources().unwrap().into_iter();
    all.find(|s| s.harness == HarnessId::Cpv).unwrap()
}

/// Two sessions built the same way: a log of changes, and a file of before VS Code 1.109.
fn chats(build: impl Fn(&Machine, &mut Chat)) -> Machine {
    let m = Machine::new();
    for (id, log) in [("a", true), ("b", false)] {
        let mut c = Chat::new(id, &m.project());
        build(&m, &mut c);
        c.save(m.home.path(), log);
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

#[test]
fn tokens_are_the_sums_of_each_request() {
    let m = priced();
    let mut c = Chat::new("a", &m.project());
    c.say().request()["modelTotals"] = json!([{"model": "claude-opus-5.6",
        "inputTokens": 11_000, "cachedTokens": 10_000, "outputTokens": 100}]);
    c.request()["promptTokens"] = json!(9_000);
    c.request()["completionTokens"] = json!(100);
    // Without the sums, the input is that of the last call.
    c.prompt("go on").say().request()["promptTokens"] = json!(500);
    c.request()["completionTokens"] = json!(50);
    c.save(m.home.path(), true);
    let p = m.only();
    assert_eq!(p.path, m.project().display().to_string());
    assert_eq!((p.sessions, p.tokens), (1, Some(3_000 + 1_000)));
}

/// Nothing says how much of the input was cached, so it is no cache break.
#[test]
fn input_that_may_be_cached_is_no_cache_break() {
    let m = chats(|_, c| {
        for _ in 0..5 {
            c.say().request()["promptTokens"] = json!(150_000);
            c.request()["completionTokens"] = json!(50);
            c.prompt("go on");
        }
        c.say();
    });
    assert!(m.findings(RuleId::CacheBreak).is_empty());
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
        let file = m.project().join("a.rs");
        for from in [1, 101, 201] {
            let args = json!({"filePath": file, "offset": from, "limit": 99});
            c.tool("read_file", args, &output(5000), json!({}));
        }
        c.say();
    });
    assert!(parts.findings(RuleId::ReRead).is_empty());
    let summarized = chats(|m, c| {
        let file = m.project().join("a.rs");
        for _ in 0..3 {
            c.read(&file, &output(5000));
            let about = &mut c.request()["result"]["metadata"];
            let round = about["toolCallRounds"][0]["id"].clone();
            about["summaries"] = json!([{"toolCallRoundId": round, "text": "We did it."}]);
            c.prompt("go on");
        }
        c.say();
    });
    assert!(summarized.findings(RuleId::ReRead).is_empty());
}

#[test]
fn a_command_that_exits_with_an_error_has_failed() {
    let m = chats(|_, c| {
        for _ in 0..3 {
            c.shell("make e2e", 2, 1, "error: connection refused");
            // The user skipped it.
            let skipped = json!({"isConfirmed": {"type": 5}});
            let ask = json!({"command": "make x"});
            c.tool("run_in_terminal", ask, "The user chose to skip", skipped);
        }
        c.say();
    });
    let f = m.finding(RuleId::RetryLoop);
    assert_eq!(f.title, "Fix what makes `make e2e` fail");
    assert!(f.why.contains("connection refused"), "{}", f.why);
}

/// A request the user stopped has no record of what the model saw.
#[test]
fn a_stopped_request_keeps_what_was_shown() {
    let m = chats(|_, c| {
        for _ in 0..3 {
            c.shell("make e2e", 2, 1, "error: connection refused");
        }
        c.request()["result"] = json!({});
    });
    let f = m.finding(RuleId::RetryLoop);
    assert_eq!(f.title, "Fix what makes `make e2e` fail");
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
}

#[test]
fn the_wait_for_the_user_is_seen() {
    let m = Machine::new();
    for n in 1..=5 {
        let mut c = Chat::new(&n.to_string(), &m.project());
        c.shell("git status", 0, 1, "clean").say();
        c.save(m.home.path(), true);
    }
    let f = m.finding(RuleId::ApprovalWait);
    assert_eq!(f.evidence[0].label, "waited 1×, 60s in all");
}

#[test]
fn edits_taken_back_and_searches_that_find_nothing_are_seen() {
    let m = chats(|m, c| {
        for n in 0..5 {
            let args = json!({"query": format!("Invoice{n}")});
            c.tool("grep_search", args, "No matches found.", json!({}));
        }
        let file = m.project().join("a.rs");
        for (old, new) in [
            ("one", "two"),
            ("two", "one"),
            ("one", "two"),
            ("two", "one"),
        ] {
            let one = json!({"filePath": file, "oldString": old, "newString": new});
            let args = json!({"explanation": "x", "replacements": [one]});
            c.tool("multi_replace_string_in_file", args, "ok", json!({}));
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
        c.say()
            .prompt("Don't touch the terraform state of staging.");
        c.say().request()["isSystemInitiated"] = json!(true);
    });
    let f = m.finding(RuleId::RepeatedCorrection);
    assert!(
        f.title.contains("mock the postgres database"),
        "{}",
        f.title
    );
}

#[test]
fn a_result_rendered_as_a_tree_has_its_text() {
    let m = chats(|_, c| {
        c.tool("grep_search", json!({"query": "x"}), "", json!({}));
        let leaf = |text: &str| json!({"type": 2, "text": text, "lineBreakBefore": true});
        let children = [leaf(&output(6_000)), leaf(&output(6_000))];
        let tree = json!({"$mid": 23, "value": {"node": {"type": 1, "children": children}}});
        let results = &mut c.request()["result"]["metadata"]["toolCallResults"];
        for (_, result) in results.as_object_mut().unwrap() {
            result["content"] = json!([tree]);
        }
        c.say();
    });
    assert_eq!(m.findings(RuleId::BigOutput).len(), 1);
}

/// What a subagent ran is only in what VS Code shows of its parent.
#[test]
fn a_subagent_is_a_session_of_its_parent() {
    let m = chats(|_, c| {
        let data = json!({"kind": "subagent", "agentName": "Explore", "description": "look",
            "result": "found"});
        let start = json!({"toolCallId": format!("sub {}", c.id), "toolSpecificData": data});
        c.tool("runSubagent", json!({"prompt": "look"}), "found", start);
        for _ in 0..3 {
            c.shell("make e2e", 2, 1, "error: connection refused");
            let own = format!("sub {}", c.id);
            let request = c.request();
            let shown = request["response"]
                .as_array_mut()
                .unwrap()
                .last_mut()
                .unwrap();
            shown["subAgentInvocationId"] = json!(own);
            let rounds = request["result"]["metadata"]["toolCallRounds"].as_array_mut();
            rounds.unwrap().pop();
        }
        c.say();
    });
    assert_eq!(m.only().sessions, 2);
    assert_eq!(m.findings(RuleId::RetryLoop).len(), 1);
}

#[test]
fn a_session_in_both_formats_counts_once() {
    let m = Machine::new();
    let mut c = Chat::new("a", &m.project());
    c.say().save(m.home.path(), false);
    c.prompt("go on").say().save(m.home.path(), true);
    // A window without a folder has no project.
    let empty = user(m.home.path()).join("globalStorage/emptyWindowChatSessions");
    Chat::new("b", &m.project()).say().save_in(&empty, true);
    let core = m.open();
    assert_eq!(source(&core).sessions, 2);
}

#[test]
fn what_cannot_be_read_is_reported() {
    let m = Machine::new();
    let mut c = Chat::new("a", &m.project());
    let path = c.say().save(m.home.path(), true);
    let text = std::fs::read_to_string(&path).unwrap();
    // The last line is still being written.
    write(&path, &format!("{text}{{\"kind\":1,\"k\":[\"cus"));
    let cpv = source(&m.open());
    assert_eq!((cpv.sessions, cpv.problems.len()), (1, 0));
    write(&path, &format!("{text}{{\n{text}"));
    let cpv = source(&m.open());
    assert_eq!(
        (cpv.sessions, cpv.problems.len()),
        (1, 1),
        "{:?}",
        cpv.problems
    );
    write(
        &path,
        &format!("{}\n", json!({"kind": 0, "v": Value::Null})),
    );
    assert_eq!(source(&m.open()).problems.len(), 1);
}

#[test]
fn a_windows_project_is_one_however_a_harness_writes_it() {
    let m = Machine::new();
    let folder = std::path::Path::new(r"C:\code\shop");
    for (id, folder) in [("a", r"C:\code\shop"), ("b", "c:/code/shop")] {
        let mut t = Transcript::new(id, folder.as_ref(), 1);
        t.calls(1);
        t.save(m.home.path());
    }
    Chat::new("c", folder).say().save(m.home.path(), true);
    let p = m.only();
    assert_eq!((p.path.as_str(), p.sessions), (r"C:\code\shop", 3));
}
