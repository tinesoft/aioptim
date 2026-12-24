//! Continue sessions: what each field gives the findings.

mod common;

use aioptim_core::{HarnessId, RuleId};
use common::continue_dev::{tokens, Chat, MODEL};
use common::{output, write, Machine};
use serde_json::json;

fn chat(m: &Machine, n: u32) -> Chat {
    Chat::new(n, m.project().to_str().unwrap())
}

fn twice(m: &Machine, build: impl Fn(&mut Chat)) {
    for n in [1, 2] {
        let mut c = chat(m, n);
        build(&mut c);
        c.save(m.home.path());
    }
}

#[test]
fn tokens_come_from_each_response_and_the_rest_from_the_sum() {
    let m = Machine::new();
    m.price(MODEL);
    let mut c = chat(&m, 1);
    c.respond((1_000, 10_000, 500, 100), json!({}));
    c.save(m.home.path());
    // 1,000 fresh, 1,000 cached, 1,000 cache writes, 1,000 out.
    assert_eq!(m.only().tokens, Some(4_000));
    // A subagent used 2,000 and 300 more.
    c.session["usage"] = tokens((3_000, 10_000, 500, 400));
    c.save(m.home.path());
    assert_eq!(m.only().tokens, Some(4_000 + 2_000 + 3_000));
}

#[test]
fn a_session_of_an_editor_has_unknown_tokens() {
    let m = Machine::new();
    let uri = format!(
        "file://{}",
        m.project().display().to_string().replace("shop", "sh%6Fp")
    );
    for (n, cwd) in [
        (1, uri.clone()),
        (2, uri.replace("file://", "vscode-remote://wsl+Ubuntu")),
    ] {
        let mut c = Chat::new(n, &cwd);
        let grep = json!({"content": output(12_000), "name": "x"});
        c.tool("grep_search", json!({"query": "x"}), "done", grep)
            .calls(1);
        for item in c.session["history"].as_array_mut().unwrap() {
            item["message"].as_object_mut().unwrap().remove("usage");
        }
        c.save(m.home.path());
    }
    let p = m.only();
    assert_eq!((p.path, p.sessions), (m.project().display().to_string(), 2));
    let f = m.finding(RuleId::BigOutput);
    assert_eq!((f.saving.tokens, f.saving.token_share), (None, None));
}

#[test]
fn reading_the_same_lines_again_is_a_re_read() {
    let m = Machine::new();
    twice(&m, |c| {
        c.read(json!({"filepath": "src/a.rs"}), &output(5000));
        let uri = format!("file://{}", m.project().join("src/a.rs").display());
        for (from, to) in [(10, 40), (20, 30)] {
            let args = json!({"filepath": uri, "startLine": from, "endLine": to});
            c.tool(
                "read_file_range",
                args,
                "done",
                json!({"content": output(1000)}),
            );
        }
        c.calls(1);
    });
    let f = m.finding(RuleId::ReRead);
    assert_eq!(f.title, "Stop re-reading src/a.rs");
    assert_eq!(f.evidence[0].label, "read 3×");
    let title = f.evidence[0].title.as_deref().unwrap();
    assert!(title.starts_with("please do "), "{title}");
}

#[test]
fn an_edit_or_a_summary_makes_no_re_read() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..3 {
            c.read(json!({"filepath": "a.rs"}), &output(1000));
            c.tool(
                "Edit",
                json!({"file_path": "a.rs"}),
                "done",
                json!({"content": "ok"}),
            );
            c.read(json!({"filepath": "b.rs"}), &output(1000));
            // An editor marks the last message, the command line adds one.
            c.respond((1, 0, 0, 1), json!({"conversationSummary": "short"}));
            c.read(json!({"filepath": "c.rs"}), &output(1000));
            c.item(json!({"message": {"role": "assistant", "content": "short"},
                "conversationSummary": "short"}));
        }
        c.calls(1);
    });
    assert!(m.findings(RuleId::ReRead).is_empty());
}

#[test]
fn a_command_that_keeps_failing_is_a_retry_loop() {
    let m = Machine::new();
    let failures = [
        (
            "Bash",
            "errored",
            json!({"content": "Error (exit code 2): connection refused"}),
        ),
        (
            "run_terminal_command",
            "done",
            json!({"content": "connection refused", "status": "Command failed with exit code 2"}),
        ),
    ];
    for (name, status, result) in failures {
        twice(&m, |c| {
            for _ in 0..3 {
                c.tool(name, json!({"command": "make e2e"}), status, result.clone());
                let denied = json!({"content": "Permission denied by user"});
                c.tool(name, json!({"command": "make all"}), "canceled", denied);
            }
            c.calls(1);
        });
        let f = m.finding(RuleId::RetryLoop);
        assert_eq!(f.title, "Fix what makes `make e2e` fail");
        assert!(f.why.contains("connection refused"), "{}", f.why);
        assert!(!f.why.contains("exit code"), "{}", f.why);
    }
}

#[test]
fn a_fork_counts_the_copied_responses_once() {
    let m = Machine::new();
    m.price(MODEL);
    let mut c = chat(&m, 1);
    c.calls(3).save(m.home.path());
    // 1,000 + 900 + 1,000 each.
    assert_eq!(m.only().tokens, Some(8_700));
    c.id = c.id.replace("0000-4000", "1111-4000");
    c.session["sessionId"] = json!(c.id);
    c.calls(1).save(m.home.path());
    let p = m.only();
    assert_eq!((p.sessions, p.tokens), (2, Some(4 * 2_900)));
}

#[test]
fn a_file_cut_short_is_reported() {
    let m = Machine::new();
    let mut c = chat(&m, 1);
    c.calls(1).save(m.home.path());
    let mut cut = chat(&m, 2);
    let path = cut.calls(1).save(m.home.path());
    write(&path, "{\"sessionId\": \"x\", \"history\": [");
    let cnt = m.source(HarnessId::Cnt);
    assert!(cnt.supported);
    assert_eq!((cnt.sessions, cnt.problems.len()), (1, 1));
    assert!(
        cnt.problems[0].starts_with("1 unreadable record"),
        "{:?}",
        cnt.problems
    );
}

#[test]
fn searches_that_find_nothing_and_undone_edits_are_seen() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..5 {
            let text = "No matches found for pattern \"x\".";
            c.tool(
                "Search",
                json!({"pattern": "x"}),
                "done",
                json!({"content": text}),
            );
        }
        for (old, new) in [
            ("one", "two"),
            ("two", "one"),
            ("one", "two"),
            ("two", "one"),
        ] {
            let edits = json!([{"old_string": old, "new_string": new}]);
            let args = json!({"file_path": "a.rs", "edits": edits});
            c.tool("MultiEdit", args, "done", json!({"content": "done"}));
        }
        c.calls(1);
    });
    assert_eq!(
        m.finding(RuleId::EmptySearch).evidence[0].label,
        "5 found nothing"
    );
    assert_eq!(m.finding(RuleId::EditRevert).evidence[0].label, "2 reverts");
}
