//! Codex CLI rollouts: what each record gives the findings.

mod common;

use aioptim_core::{Aioptim, HarnessId, RuleId, SourceReport};
use common::rollout::{Rollout, MODEL};
use common::{last_30_days, output, write, Machine};
use serde_json::json;

fn twice(m: &Machine, build: impl Fn(&mut Rollout)) {
    for n in [1, 2] {
        let mut r = Rollout::new(n, &m.project());
        build(&mut r);
        r.save(m.home.path());
    }
}

/// A price where every kind of token shows in the total: input 1, output 10, cached 0.1.
fn priced(m: &Machine) {
    m.config(&format!(
        "[prices.\"{MODEL}\"]\ninput = 1.0\noutput = 10.0\ncache_read = 0.1\ncache_write = 2.0\n"
    ));
}

fn tokens(m: &Machine) -> u64 {
    m.only().tokens.unwrap()
}

fn source(core: &Aioptim) -> SourceReport {
    let mut all = core.sources().unwrap().into_iter();
    all.find(|s| s.harness == HarnessId::Cdx).unwrap()
}

#[test]
fn tokens_are_counted_once_per_response() {
    let m = Machine::new();
    priced(&m);
    let mut r = Rollout::new(1, &m.project());
    r.say().tokens((10_000, 4_000, 100));
    r.repeat_tokens((10_000, 4_000, 100));
    r.say().tokens((11_000, 10_000, 200));
    r.save(m.home.path());
    // 6,000 fresh + 400 for the cached + 1,000 out, then 1,000 + 1,000 + 2,000.
    assert_eq!(tokens(&m), 7_400 + 4_000);
}

#[test]
fn a_usage_record_replaces_the_running_count() {
    let m = Machine::new();
    priced(&m);
    let mut r = Rollout::new(1, &m.project());
    r.say();
    r.usage_record("resp_1", MODEL, (10_000, 4_000, 1_000, 100));
    r.tokens((10_000, 4_000, 100));
    // A compaction is billed too, though it writes no response.
    r.usage_record("resp_2", MODEL, (2_000, 0, 0, 0));
    r.line("compacted", json!({"message": ""}));
    r.tokens((2_000, 0, 0));
    r.save(m.home.path());
    // 5,000 fresh + 400 cached + 2,000 written + 1,000 out.
    assert_eq!(tokens(&m), 8_400 + 2_000);
}

#[test]
fn an_archived_and_compressed_rollout_is_still_the_same_session() {
    let m = Machine::new();
    let build = |r: &mut Rollout| {
        for _ in 0..3 {
            r.exec("cat src/a.rs", 0, 1, &output(5000));
        }
        r.calls(1);
    };
    twice(&m, build);
    let before = m.only();
    for n in [1, 2] {
        let mut r = Rollout::new(n, &m.project());
        build(&mut r);
        std::fs::remove_file(r.path(m.home.path())).unwrap();
        r.save_archived(m.home.path());
    }
    let after = m.only();
    assert_eq!((after.sessions, after.tokens), (2, before.tokens));
    assert_eq!(m.finding(RuleId::ReRead).evidence.len(), 2);

    // A machine that only ever saw the archive reads the same.
    let fresh = Machine::new();
    for n in [1, 2] {
        let mut r = Rollout::new(n, &fresh.project());
        build(&mut r);
        r.save_archived(fresh.home.path());
    }
    assert_eq!(fresh.only().tokens, before.tokens);
}

#[test]
fn reading_the_same_lines_with_shell_commands_is_a_re_read() {
    let m = Machine::new();
    twice(&m, |r| {
        r.exec("cat src/a.rs", 0, 1, &output(5000));
        r.exec("sed -n '10,40p' src/a.rs", 0, 1, &output(1000));
        r.exec("nl -ba src/a.rs | sed -n '20,30p'", 0, 1, &output(1000));
        r.calls(1);
    });
    let f = m.finding(RuleId::ReRead);
    assert_eq!(f.title, "Stop re-reading src/a.rs");
    assert_eq!(f.evidence[0].label, "read 3×");
    let title = f.evidence[0].title.as_deref().unwrap();
    assert!(title.starts_with("please do "), "{title}");
}

#[test]
fn other_lines_an_edit_or_a_cut_output_make_no_re_read() {
    let m = Machine::new();
    twice(&m, |r| {
        for lines in ["1,50", "51,100", "101,150"] {
            r.exec(&format!("sed -n '{lines}p' a.rs"), 0, 1, &output(1000));
        }
        for _ in 0..3 {
            r.exec("cat b.rs", 0, 1, &output(1000)).patch("b.rs");
            r.exec("cat c.rs | grep x", 0, 1, &output(1000));
        }
        let cut = format!("{}…90 tokens truncated…", output(1000));
        r.exec("cat d.rs", 0, 1, &cut);
        r.exec("sed -n '900,910p' d.rs", 0, 1, &output(1000));
        r.exec("sed -n '900,905p' d.rs", 0, 1, &output(1000));
        r.calls(1);
    });
    assert!(m.findings(RuleId::ReRead).is_empty());
}

#[test]
fn a_command_that_keeps_failing_is_a_retry_loop() {
    let m = Machine::new();
    twice(&m, |r| {
        for _ in 0..3 {
            r.exec("make e2e", 2, 1, "error: connection refused");
        }
        r.calls(1);
    });
    let f = m.finding(RuleId::RetryLoop);
    assert_eq!(f.title, "Fix what makes `make e2e` fail");
    assert!(f.why.contains("connection refused"), "{}", f.why);
}

#[test]
fn a_command_that_was_refused_or_fixed_in_between_is_no_loop() {
    let m = Machine::new();
    twice(&m, |r| {
        for _ in 0..3 {
            let id = r.ask("exec_command", json!({"cmd": "make e2e"}));
            r.answer(&id, "exec command rejected by user");
            r.exec("make lint", 1, 1, "error: unused").patch("a.rs");
        }
        r.calls(1);
    });
    assert!(m.findings(RuleId::RetryLoop).is_empty());
}

#[test]
fn a_slow_command_is_timed_until_it_ends_without_the_wait_for_permission() {
    let m = Machine::new();
    twice(&m, |r| {
        for _ in 0..3 {
            // It outlives its call, and the model polls it.
            let id = r.ask("exec_command", json!({"cmd": "cargo test"}));
            r.wait(10);
            r.answer(
                &id,
                "Wall time: 10.0 seconds\nProcess running with session ID 7\nOutput:\n",
            );
            r.tokens((10_000, 9_000, 100));
            let id = r.ask("write_stdin", json!({"session_id": 7, "chars": ""}));
            r.wait(90);
            r.answer(
                &id,
                "Wall time: 90.0 seconds\nProcess exited with code 0\nOutput:\nok",
            );
            r.tokens((10_000, 9_000, 100));
            // 100 s until its result, of which the user took 90 to say yes.
            let id = r.ask("shell_command", json!({"command": "npm test"}));
            r.wait(100);
            r.answer(&id, "Exit code: 0\nWall time: 10 seconds\nOutput:\nok");
            r.tokens((10_000, 9_000, 100));
        }
    });
    let f = m.finding(RuleId::SlowCommand);
    assert_eq!(f.title, "Run less with `cargo test`");
    assert_eq!(f.evidence[0].label, "ran 3×, 100s each");
}

#[test]
fn a_command_left_running_while_the_model_works_has_no_duration() {
    let m = Machine::new();
    twice(&m, |r| {
        for _ in 0..3 {
            let id = r.ask("exec_command", json!({"cmd": "npm run dev"}));
            r.answer(
                &id,
                "Wall time: 1.0 seconds\nProcess running with session ID 7\nOutput:\n",
            );
            r.exec("ls", 0, 90, "a.rs");
            let id = r.ask("write_stdin", json!({"session_id": 7, "chars": "\u{3}"}));
            r.answer(
                &id,
                "Wall time: 1.0 seconds\nProcess exited with code 0\nOutput:\n",
            );
            r.calls(1);
        }
    });
    assert!(m.findings(RuleId::SlowCommand).is_empty());
}

#[test]
fn commands_that_a_script_ran_are_read_from_their_own_records() {
    let m = Machine::new();
    twice(&m, |r| {
        for n in 0..3 {
            let id = r.ask("exec", json!({}));
            r.wait(1).event(json!({"type": "item_completed", "item": {
                "type": "CommandExecution", "id": format!("nested_{n}"), "source": "agent",
                "command": ["bash", "-lc", "make e2e"], "cwd": m.project(), "status": "failed",
                "aggregated_output": "error: connection refused", "exit_code": 2,
                "duration": {"secs": 1, "nanos": 0}}}));
            r.answer(&id, "Script completed\nOutput:\nfailed");
            r.tokens((10_000, 9_000, 100));
        }
        r.calls(1);
    });
    let f = m.finding(RuleId::RetryLoop);
    assert_eq!(f.title, "Fix what makes `make e2e` fail");
}

#[test]
fn an_mcp_tool_is_named_after_its_server() {
    let m = Machine::new();
    twice(&m, |r| {
        let id = r.ask("get_page", json!({}));
        r.event(json!({"type": "mcp_tool_call_end", "call_id": id,
            "invocation": {"server": "docs", "tool": "get_page"},
            "duration": {"secs": 1, "nanos": 0}, "result": {"Ok": {"content": []}}}));
        r.answer(&id, &output(12_000)).tokens((10_000, 9_000, 100));
        r.calls(1);
    });
    let f = m.finding(RuleId::BigOutput);
    assert_eq!(f.title, "Shorten the output of `mcp__docs__get_page`");
}

#[test]
fn a_context_sent_again_at_full_price_is_a_cache_break() {
    let m = Machine::new();
    twice(&m, |r| {
        r.say().tokens((100_000, 90_000, 100));
        r.turn("gpt-6.2-sol").wait(5).say();
        r.tokens((101_000, 0, 100));
    });
    let f = m.finding(RuleId::CacheBreak);
    assert_eq!(f.title, "Choose the model before the first prompt");
}

#[test]
fn a_usage_limit_or_a_compaction_is_no_cache_break() {
    let m = Machine::new();
    twice(&m, |r| {
        r.say().tokens((100_000, 90_000, 100));
        r.event(json!({"type": "task_complete", "turn_id": "t", "error": {
            "message": "limit", "codex_error_info": "usage_limit_exceeded"}}));
        r.say().tokens((101_000, 0, 100));
        r.line("compacted", json!({"message": ""}));
        r.tokens((102_000, 90_000, 100));
        r.say().tokens((30_000, 0, 100));
    });
    assert!(m.findings(RuleId::CacheBreak).is_empty());
}

#[test]
fn a_fork_counts_the_copied_tokens_once() {
    let m = Machine::new();
    let mut r = Rollout::new(1, &m.project());
    r.calls(3);
    let original = r.save(m.home.path());
    let alone = tokens(&m);
    let mut fork = Rollout::with_meta(2, &m.project(), json!({"forked_from_id": r.id}));
    let head = fork.text();
    fork.turn(MODEL).calls(1);
    let own = fork.text()[head.len()..].to_owned();
    let copied = std::fs::read_to_string(original).unwrap();
    let meta = head.lines().next().unwrap();
    write(&fork.path(m.home.path()), &format!("{meta}\n{copied}{own}"));
    let p = m.only();
    assert_eq!(p.sessions, 2);
    assert_eq!(p.tokens, Some(alone / 3 * 4));
}

#[test]
fn a_subagent_counts_with_its_parent_and_without_what_it_inherited() {
    let m = Machine::new();
    let mut parent = Rollout::new(1, &m.project());
    parent.calls(1);
    parent.save(m.home.path());
    let alone = tokens(&m);
    let meta = json!({"parent_thread_id": parent.id, "history_mode": "paginated",
        "subagent_history_start_ordinal": 6});
    let mut child = Rollout::with_meta(2, &m.project(), meta);
    child.calls(2);
    child.save(m.home.path());
    let p = m.only();
    assert_eq!((p.sessions, p.tokens), (1, Some(alone * 2)));
}

#[test]
fn names_warnings_and_a_line_being_written() {
    let m = Machine::new();
    for n in [1, 2] {
        let mut r = Rollout::new(n, &m.project());
        for _ in 0..3 {
            r.exec("cat a.rs", 0, 1, &output(5000));
        }
        r.calls(1);
        let path = r.save(m.home.path());
        write(&path, &(r.text() + "{\"timestamp\": \"20"));
        write(
            &m.home.path().join(".codex/session_index.jsonl"),
            &format!("{{\"id\":\"{}\",\"thread_name\":\"Fix checkout\"}}\n", r.id),
        );
    }
    let core = m.open();
    let cdx = source(&core);
    assert!(cdx.supported);
    assert_eq!((cdx.sessions, cdx.problems.len()), (2, 0));
    let found = core.findings(&last_30_days()).unwrap().projects.remove(0);
    let titles: Vec<_> = found.findings[0]
        .evidence
        .iter()
        .map(|e| e.title.clone().unwrap())
        .collect();
    assert!(titles.contains(&"Fix checkout".to_owned()), "{titles:?}");

    let mut r = Rollout::with_meta(3, &m.project(), json!({"history_mode": "future"}));
    r.calls(1);
    r.save(m.home.path());
    assert_eq!(
        source(&m.open()).problems,
        ["unknown format: history mode future"]
    );
}

#[test]
fn a_patch_that_undoes_another_is_a_revert() {
    let m = Machine::new();
    let patch = |old: &str, new: &str| {
        format!(
            "*** Begin Patch\n*** Update File: src/a.rs\n@@\n ctx\n-{old}\n+{new}\n*** End Patch\n"
        )
    };
    twice(&m, |r| {
        for (old, new) in [("a", "b"), ("b", "a"), ("a", "c"), ("c", "a")] {
            let id = r.ask("apply_patch", json!({"input": patch(old, new)}));
            r.answer(&id, "Success. Updated the following files:\nM src/a.rs\n");
            r.tokens((10_000, 9_000, 100));
        }
        r.calls(1);
    });
    assert_eq!(m.finding(RuleId::EditRevert).evidence[0].label, "2 reverts");
}

#[test]
fn a_correction_is_read_from_what_the_user_wrote() {
    let m = Machine::new();
    twice(&m, |r| {
        r.calls(1);
        r.user("Don't mock the postgres database.").calls(1);
    });
    assert_eq!(m.findings(RuleId::RepeatedCorrection).len(), 1);
}
