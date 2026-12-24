//! Factory Droid sessions: what each record gives the findings.

mod common;

use aioptim_core::{HarnessId, RuleId};
use common::droid::{Chat, MODEL};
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
fn the_sum_beside_a_session_is_its_tokens() {
    let m = Machine::new();
    m.price(MODEL);
    let mut c = Chat::new(1, &m.project());
    c.say(MODEL).say(MODEL).save(m.home.path());
    // 40,000 fresh, 20,000 cached, 20,000 cache writes, 20,000 out.
    assert_eq!(m.only().tokens, Some(100_000));
    assert_eq!(m.only().usd, Some(0.1));

    // Droid writes the sum after the transcript.
    c.settings["tokenUsage"]["inputTokens"] = json!(50_000);
    write(
        &c.path(m.home.path()).with_extension("settings.json"),
        &c.settings.to_string(),
    );
    assert_eq!(m.only().tokens, Some(110_000));
}

#[test]
fn a_new_line_costs_something_when_only_a_sum_is_recorded() {
    let m = Machine::new();
    m.price(MODEL);
    let big = |c: &mut Chat| {
        c.tool("Grep", json!({"pattern": "x"}), 1, &output(12_000), false)
            .say(MODEL);
    };
    twice(&m, big);
    let f = m.finding(RuleId::BigOutput);
    // 11,000 tokens are written once in 2 sessions. The line is sent with the 2 calls that each
    // session shows: written once, then read.
    let line = f.fix.always_loaded as f64;
    let saved = 2.0 * (11_000.0 * 2.0 - line * 2.1);
    assert_eq!(f.saving.tokens, Some(saved as u64));
    assert!(f.fix.text.contains("may cost more"), "{}", f.fix.text);

    // The same line in 1,000 more sessions would cost more than it saves.
    for n in 3..1000 {
        let mut c = Chat::new(n, &m.project());
        c.say(MODEL).say(MODEL).save(m.home.path());
    }
    assert!(m.findings(RuleId::BigOutput).is_empty());
}

#[test]
fn tokens_shared_by_two_models_have_no_price() {
    let m = Machine::new();
    m.price(MODEL);
    let mut c = Chat::new(1, &m.project());
    c.say(MODEL).say("other").save(m.home.path());
    assert_eq!(m.only().usd, None);
}

#[test]
fn a_session_without_the_sum_has_unknown_savings() {
    let m = Machine::new();
    twice(&m, |c| {
        c.settings = json!({"model": MODEL});
        c.tool("Grep", json!({"pattern": "x"}), 1, &output(12_000), false)
            .say(MODEL);
    });
    let f = m.finding(RuleId::BigOutput);
    assert_eq!(f.saving.tokens, None);
}

#[test]
fn reading_the_same_lines_again_is_a_re_read() {
    let m = Machine::new();
    twice(&m, |c| {
        let file = m.project().join("src/a.rs");
        c.read(json!({"file_path": file}), &output(5000));
        c.read(
            json!({"file_path": file, "offset": 9, "limit": 30}),
            &output(1000),
        );
        c.read(
            json!({"file_path": file, "offset": 19, "limit": 10}),
            &output(1000),
        );
        c.say(MODEL);
    });
    let f = m.finding(RuleId::ReRead);
    assert_eq!(f.title, "Stop re-reading src/a.rs");
    assert_eq!(f.evidence[0].label, "read 3×");
    let title = f.evidence[0].title.as_deref().unwrap();
    assert!(title.starts_with("please do "), "{title}");
}

#[test]
fn an_edit_a_patch_or_a_compaction_makes_no_re_read() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..3 {
            c.read(json!({"file_path": "a.rs"}), &output(1000));
            c.tool(
                "Edit",
                json!({"file_path": "a.rs", "old_str": "a", "new_str": "b"}),
                1,
                "ok",
                false,
            );
            c.read(json!({"file_path": "b.rs"}), &output(1000));
            let patch =
                "*** Begin Patch\n*** Update File: c.rs\n*** Update File: b.rs\n*** End Patch";
            c.tool("ApplyPatch", json!({"input": patch}), 1, "ok", false);
            c.read(json!({"file_path": "d.rs"}), &output(1000));
            c.record(json!({"type": "compaction_state", "summaryText": "x"}));
        }
        c.say(MODEL);
    });
    assert!(m.findings(RuleId::ReRead).is_empty());
}

#[test]
fn a_command_that_keeps_failing_is_a_retry_loop() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..3 {
            c.shell("make e2e", 2, 1, "error: connection refused");
            let stopped = "Error: Tool execution cancelled by user";
            c.tool("Execute", json!({"command": "make all"}), 1, stopped, true);
        }
        c.say(MODEL);
    });
    let f = m.finding(RuleId::RetryLoop);
    assert_eq!(f.title, "Fix what makes `make e2e` fail");
    assert!(f.why.contains("connection refused"), "{}", f.why);
}

#[test]
fn a_command_is_timed_until_its_result() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..3 {
            c.shell("cargo test", 0, 100, "ok");
        }
        c.say(MODEL);
    });
    let f = m.finding(RuleId::SlowCommand);
    assert_eq!(f.evidence[0].label, "ran 3×, 100s each");
}

#[test]
fn an_mcp_tool_keeps_its_name() {
    let m = Machine::new();
    twice(&m, |c| {
        c.tool("docs___get", json!({}), 1, &output(12_000), false)
            .say(MODEL);
    });
    let f = m.finding(RuleId::BigOutput);
    assert_eq!(f.title, "Shorten the output of `docs___get`");
}

#[test]
fn subagents_count_with_their_parent() {
    let m = Machine::new();
    m.price(MODEL);
    let mut parent = Chat::new(1, &m.project());
    parent.say(MODEL);
    parent.save(m.home.path());
    let mut tagged = Chat::new(2, &m.project());
    tagged.say(MODEL);
    tagged.settings["tags"] =
        json!([{"name": "subagent", "metadata": {"callingSessionId": parent.id}}]);
    tagged.save(m.home.path());
    // Another shape: the parent is in the first record, and the message is not nested.
    let mut flat = Chat::new(3, &m.project());
    let ms = flat.clock.timestamp_millis();
    flat.record(
        json!({"type": "message", "id": "x", "timestamp": ms, "role": "assistant", "text": "ok"}),
    );
    flat.settings["model"] = json!(MODEL);
    let text = flat.text().replacen(
        "{",
        &format!("{{\"callingSessionId\":\"{}\",", parent.id),
        1,
    );
    flat.save(m.home.path());
    write(&flat.path(m.home.path()), &text);
    let p = m.only();
    assert_eq!((p.sessions, p.tokens), (1, Some(300_000)));
}

#[test]
fn text_droid_adds_is_no_prompt_and_an_empty_message_no_call() {
    let m = Machine::new();
    let reminder = json!([{"type": "text", "text": "<system-reminder>\nx\n</system-reminder>"}]);
    // Nothing here is a call, so there is no session.
    let mut c = Chat::new(1, &m.project());
    c.message(
        "assistant",
        json!([{"type": "text", "text": ""}]),
        json!({}),
    );
    c.save(m.home.path());
    let mut c = Chat::new(2, &m.project());
    c.message("user", reminder, json!({"visibility": "llm_only"}))
        .say(MODEL);
    // An older session, outside a project's folder.
    c.save_as(
        &m.home
            .path()
            .join(".factory/sessions")
            .join(format!("{}.jsonl", c.id)),
    );
    let fdr = m.source(HarnessId::Fdr);
    assert!(fdr.supported);
    assert_eq!((fdr.sessions, fdr.problems.len()), (1, 0));
}

#[test]
fn searches_that_find_nothing_and_undone_edits_are_seen() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..5 {
            c.tool(
                "Grep",
                json!({"pattern": "x"}),
                1,
                "No matches found",
                false,
            );
        }
        for (old, new) in [
            ("one", "two"),
            ("two", "one"),
            ("one", "two"),
            ("two", "one"),
        ] {
            let input = json!({"file_path": "a.rs", "old_str": old, "new_str": new});
            c.tool("Edit", input, 1, "done", false);
        }
        c.say(MODEL);
    });
    assert_eq!(
        m.finding(RuleId::EmptySearch).evidence[0].label,
        "5 found nothing"
    );
    assert_eq!(m.finding(RuleId::EditRevert).evidence[0].label, "2 reverts");
}
