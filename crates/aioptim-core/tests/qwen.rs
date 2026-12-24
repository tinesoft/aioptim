//! Qwen Code transcripts: what each record gives the findings.

mod common;

use aioptim_core::{HarnessId, RuleId};
use common::qwen::{shell_text, Chat, MODEL};
use common::{output, write, Machine};
use serde_json::json;

fn twice(m: &Machine, build: impl Fn(&mut Chat)) {
    for n in [1, 2] {
        let mut c = Chat::new(n, &m.project());
        build(&mut c);
        c.save(m.home.path());
    }
}

fn tokens(m: &Machine) -> u64 {
    m.only().tokens.unwrap()
}

#[test]
fn cached_tokens_are_not_fresh_and_reasoning_is_output() {
    let m = Machine::new();
    m.price(MODEL);
    let mut c = Chat::new(1, &m.project());
    let text = json!([{"text": "hm", "thought": true}, {"text": "ok"}]);
    c.respond((10_000, 4_000, 100, 0), text.clone());
    c.respond((11_000, 10_000, 100, 50), text);
    c.save(m.home.path());
    // 6,000 fresh + 400 cached + 1,000 out, then 1,000 + 1,000 + 1,500.
    assert_eq!(tokens(&m), 7_400 + 3_500);
}

#[test]
fn a_compaction_is_billed_wherever_its_tokens_are_kept() {
    for beside in [false, true] {
        let m = Machine::new();
        m.price(MODEL);
        let mut c = Chat::new(1, &m.project());
        c.calls(1).wait(1).telemetry(json!({
            "event.name": "qwen-code.api_response", "model": MODEL, "prompt_id": "x########0",
            "input_token_count": 1, "output_token_count": 1, "total_token_count": 2}));
        c.telemetry(json!({
            "event.name": "qwen-code.api_response", "model": MODEL, "prompt_id": "compress-1",
            "input_token_count": 5_000, "cached_content_token_count": 0,
            "output_token_count": 200, "total_token_count": 5_200}));
        if beside {
            let record = c.pop();
            let path = c.path(m.home.path()).with_extension("telemetry.json");
            write(&path, &format!("{record}\n"));
        }
        c.record(
            "system",
            json!({"subtype": "chat_compression", "systemPayload": {}}),
        );
        c.calls(1).save(m.home.path());
        // Two calls of 1,000 + 900 + 1,000, and 5,000 + 2,000.
        assert_eq!(tokens(&m), 5_800 + 7_000);
    }
}

#[test]
fn reading_the_same_lines_again_is_a_re_read() {
    let m = Machine::new();
    twice(&m, |c| {
        let file = m.project().join("src/a.rs");
        c.read(json!({"file_path": file}), &output(5000));
        c.read(
            json!({"file_path": "src/a.rs", "offset": 9, "limit": 30}),
            &output(1000),
        );
        c.read(
            json!({"file_path": file, "offset": 19, "limit": 10}),
            &output(1000),
        );
        c.calls(1);
    });
    let f = m.finding(RuleId::ReRead);
    assert_eq!(f.title, "Stop re-reading src/a.rs");
    assert_eq!(f.evidence[0].label, "read 3×");
    let title = f.evidence[0].title.as_deref().unwrap();
    assert!(title.starts_with("please do "), "{title}");
}

#[test]
fn other_lines_an_edit_or_a_compaction_make_no_re_read() {
    let m = Machine::new();
    twice(&m, |c| {
        for from in [0, 50, 100] {
            c.read(
                json!({"file_path": "a.rs", "offset": from, "limit": 50}),
                &output(1000),
            );
            // The harness's own limit cut the first read.
            let cut = format!(
                "Showing lines {}-{} of 900 total lines.\n\n---\n\n{}",
                from + 1,
                from + 50,
                output(1000)
            );
            c.read(json!({"file_path": "d.rs"}), &cut);
            c.read(json!({"file_path": "b.rs"}), &output(1000));
            let id = c.ask(
                "edit",
                json!({"file_path": "b.rs", "old_string": "a", "new_string": "b"}),
            );
            c.answer(&id, "success", "ok");
            c.read(json!({"file_path": "c.rs"}), &output(1000));
            c.record(
                "system",
                json!({"subtype": "chat_compression", "systemPayload": {}}),
            );
        }
        c.calls(1);
    });
    assert!(m.findings(RuleId::ReRead).is_empty());
}

#[test]
fn a_command_that_keeps_failing_is_a_retry_loop() {
    // Older versions call it a success.
    for status in ["error", "success"] {
        let m = Machine::new();
        twice(&m, |c| {
            for _ in 0..3 {
                let id = c.ask("run_shell_command", json!({"command": "make e2e"}));
                c.wait(1)
                    .answer(&id, status, &shell_text(2, "error: connection refused"));
            }
            c.calls(1);
        });
        let f = m.finding(RuleId::RetryLoop);
        assert_eq!(f.title, "Fix what makes `make e2e` fail");
        assert!(f.why.contains("connection refused"), "{}", f.why);
    }
}

#[test]
fn a_refused_command_or_an_empty_search_is_no_loop() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..3 {
            let id = c.ask("run_shell_command", json!({"command": "make e2e"}));
            c.answer(&id, "cancelled", "[Operation Cancelled] Reason: error");
            c.shell("grep x a.rs", 1, 1, "(empty)");
        }
        c.calls(1);
    });
    assert!(m.findings(RuleId::RetryLoop).is_empty());
}

#[test]
fn a_command_is_timed_without_the_wait_for_permission() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..3 {
            c.shell("cargo test", 0, 100, "ok");
            // 100 s until its result, of which the user took 90 to say yes.
            let id = c.ask("run_shell_command", json!({"command": "npm test"}));
            c.wait(100);
            let end = c.clock.timestamp_millis();
            c.telemetry(
                json!({"event.name": "tool_lifecycle", "phase": "ended", "callId": id,
                "startedAt": end - 10_000, "endedAt": end}),
            );
            c.answer(&id, "success", &shell_text(0, "ok"));
            let id = c.ask(
                "run_shell_command",
                json!({"command": "npm run dev", "is_background": true}),
            );
            c.wait(100)
                .answer(&id, "success", "Background shell started.");
        }
        c.calls(1);
    });
    let f = m.finding(RuleId::SlowCommand);
    assert_eq!(f.title, "Run less with `cargo test`");
    assert_eq!(f.evidence[0].label, "ran 3×, 100s each");
}

#[test]
fn an_mcp_tool_called_through_another_keeps_its_name() {
    let m = Machine::new();
    twice(&m, |c| {
        let id = c.ask(
            "tool_call",
            json!({"name": "mcp__docs__get", "arguments": {}}),
        );
        c.answer(&id, "success", &output(12_000)).calls(1);
    });
    let f = m.finding(RuleId::BigOutput);
    assert_eq!(f.title, "Shorten the output of `mcp__docs__get`");
}

#[test]
fn a_subagent_counts_with_its_parent() {
    let m = Machine::new();
    m.price(MODEL);
    let mut parent = Chat::new(1, &m.project());
    parent.calls(1).save(m.home.path());
    // Its records name no model, and its tools follow the response in their own.
    let mut child = Chat::new(2, &m.project());
    let usage =
        json!({"promptTokenCount": 1_000, "candidatesTokenCount": 100, "totalTokenCount": 1_100});
    child.record(
        "assistant",
        json!({"message": {"role": "model", "parts": [{"text": "ok"}]}, "usageMetadata": usage}),
    );
    for id in ["a", "b"] {
        child.record(
            "assistant",
            json!({"message": {"role": "model", "parts": [
            {"functionCall": {"id": id, "name": "glob", "args": {}}}]}}),
        );
    }
    child
        .answer("a", "success", "x")
        .answer("b", "success", "x");
    let folder = parent
        .folder(m.home.path())
        .join("subagents")
        .join(&parent.id);
    write(&folder.join("agent-x.jsonl"), &child.text());
    write(
        &folder.join("agent-x.meta.json"),
        &json!({"model": MODEL}).to_string(),
    );
    let p = m.only();
    assert_eq!((p.sessions, p.tokens), (1, Some(2_900 + 2_000)));
}

#[test]
fn a_branch_counts_the_copied_calls_once() {
    let m = Machine::new();
    let mut c = Chat::new(1, &m.project());
    c.calls(3).save(m.home.path());
    let alone = tokens(&m);
    let id = c.id.replace("0000-4000", "1111-4000");
    c.calls(1);
    let copy = c.text().replace(
        &format!("\"sessionId\":\"{}\"", c.id),
        &format!("\"sessionId\":\"{id}\""),
    );
    write(
        &c.path(m.home.path()).with_file_name(format!("{id}.jsonl")),
        &copy,
    );
    let p = m.only();
    assert_eq!((p.sessions, p.tokens), (2, Some(alone / 3 * 4)));
}

#[test]
fn archived_moved_and_unknown_sessions() {
    let m = Machine::new();
    let home = m.home.path();
    let mut c = Chat::new(1, &m.project().join(".qwen/worktrees/fix"));
    c.calls(1);
    let archive = c.folder(home).join("chats/archive");
    // Two records on a line, and a line still being written.
    let text = c.text().replacen("}\n{", "}{", 1) + "{\"uuid\": \"";
    write(&archive.join(format!("{}.jsonl", c.id)), &text);
    write(&archive.join(format!("{}.title.json", c.id)), "{}");
    let mut moved = Chat::new(2, &m.project());
    moved.calls(1);
    write(
        &home
            .join("elsewhere/projects/x/chats")
            .join(format!("{}.jsonl", moved.id)),
        &moved.text(),
    );
    write(
        &home.join(".qwen/settings.json"),
        "{\"advanced\": {\"runtimeOutputDir\": \"~/elsewhere\"}}",
    );
    let p = m.only();
    assert_eq!((p.path, p.sessions), (m.project().display().to_string(), 2));
    let qwn = m.source(HarnessId::Qwn);
    assert!(qwn.supported);
    assert_eq!((qwn.sessions, qwn.problems.len()), (2, 0));

    let mut c = Chat::new(3, &m.project());
    c.record("system", json!({"subtype": "managed_session_header_v1"}));
    c.calls(1).save(home);
    assert_eq!(
        m.source(HarnessId::Qwn).problems,
        ["unknown format: managed session"]
    );
}

#[test]
fn searches_that_find_nothing_and_undone_edits_are_seen() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..5 {
            let id = c.ask("grep_search", json!({"pattern": "x"}));
            c.answer(
                &id,
                "success",
                "No matches found for pattern \"x\" in the workspace directory.",
            );
        }
        for (old, new) in [
            ("one", "two"),
            ("two", "one"),
            ("one", "two"),
            ("two", "one"),
        ] {
            let args = json!({"file_path": "a.rs", "old_string": old, "new_string": new});
            let id = c.ask("edit", args);
            c.answer(&id, "success", "done");
        }
        c.calls(1);
    });
    assert_eq!(
        m.finding(RuleId::EmptySearch).evidence[0].label,
        "5 found nothing"
    );
    assert_eq!(m.finding(RuleId::EditRevert).evidence[0].label, "2 reverts");
}

#[test]
fn a_long_file_read_in_one_go_is_a_whole_read() {
    let m = Machine::new();
    twice(&m, |c| {
        let head = "Showing lines 1-1800 of 2000 total lines.\n\n---\n\n";
        c.read(
            json!({"file_path": "long.rs"}),
            &format!("{head}{}", output(9000)),
        );
        c.calls(1);
    });
    assert_eq!(m.finding(RuleId::WholeRead).evidence[0].label, "2000 lines");
}

#[test]
fn waiting_for_permission_is_seen_when_a_tool_is_alone() {
    let m = Machine::new();
    for n in 1..=5 {
        let mut c = Chat::new(n, &m.project());
        for _ in 0..2 {
            let id = c.ask("run_shell_command", json!({"command": "git status"}));
            let from = c.wait(60).clock.timestamp_millis();
            let to = c.wait(1).clock.timestamp_millis();
            c.telemetry(json!({"event.name": "tool_lifecycle", "callId": id,
                "startedAt": from, "endedAt": to}));
            c.answer(&id, "success", &shell_text(0, "clean"));
        }
        c.calls(1).save(m.home.path());
    }
    let f = m.finding(RuleId::ApprovalWait);
    assert_eq!(f.evidence[0].label, "waited 2×, 120s in all");
}

#[test]
fn a_subagent_that_returns_little_is_costly() {
    let m = Machine::new();
    for n in [1, 3] {
        let mut parent = Chat::new(n, &m.project());
        parent.calls(1).save(m.home.path());
        let mut child = Chat::new(n + 1, &m.project());
        for _ in 0..3 {
            child.respond((90_000, 0, 100, 0), json!([{"text": "found it"}]));
        }
        let folder = parent
            .folder(m.home.path())
            .join("subagents")
            .join(&parent.id);
        let meta = json!({"model": MODEL, "agentType": "explorer"});
        write(&folder.join("agent-x.jsonl"), &child.text());
        write(&folder.join("agent-x.meta.json"), &meta.to_string());
    }
    let f = m.finding(RuleId::CostlySubagent);
    assert!(
        f.title.contains("explorer") || f.why.contains("explorer"),
        "{} {}",
        f.title,
        f.why
    );
}
