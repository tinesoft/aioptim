//! Vibe sessions: what each entry gives the findings.

mod common;

use std::fs;
use std::io::Write;

use aioptim_core::{HarnessId, RuleId};
use common::vibe::{shell_state, Chat, MODEL};
use common::{output, write, Machine};
use flate2::{write::GzEncoder, Compression};
use serde_json::json;

fn twice(m: &Machine, build: impl Fn(&mut Chat)) {
    for n in [1, 2] {
        let mut c = Chat::new(n, &m.project());
        build(&mut c);
        c.save(m.home.path());
    }
}

#[test]
fn the_sum_of_a_session_is_its_tokens() {
    let m = Machine::new();
    m.price(MODEL);
    let mut c = Chat::new(1, &m.project());
    c.say().save(m.home.path());
    // 60,000 fresh, 20,000 cached, 20,000 out.
    let p = m.only();
    assert_eq!(
        (p.path, p.tokens),
        (m.project().display().to_string(), Some(100_000))
    );
    assert_eq!(p.usd, Some(0.1));
    // Nothing says which model used how much.
    c.entry(
        "checkpoint",
        json!({"kind": "model_change", "details": {"model": "other"}}),
    );
    c.say().save(m.home.path());
    c.point(m.home.path(), json!({"snapshot_sequence": 100}));
    assert_eq!(m.only().usd, None);
}

#[test]
fn reading_the_same_lines_again_is_a_re_read() {
    let m = Machine::new();
    twice(&m, |c| {
        let file = m.project().join("src/a.rs");
        c.read(json!({"path": file}), (0, 90), &output(5000));
        c.read(
            json!({"path": "src/a.rs", "offset": 9, "limit": 30}),
            (9, 30),
            &output(1000),
        );
        c.read(
            json!({"path": file, "offset": 19, "limit": 10}),
            (19, 10),
            &output(1000),
        );
        c.say();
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
            let part = json!({"path": "a.rs", "offset": from, "limit": 50});
            c.read(part, (from, 50), &output(1000));
            c.read(json!({"path": "b.rs"}), (0, 9), &output(1000));
            c.tool(
                "file_system.edit",
                json!({"file_path": "b.rs"}),
                1,
                json!({"status": "completed"}),
            );
            c.read(json!({"path": "c.rs"}), (0, 9), &output(1000));
            c.entry("checkpoint", json!({"kind": "compaction", "details": {}}));
        }
        c.say();
    });
    assert!(m.findings(RuleId::ReRead).is_empty());
}

#[test]
fn a_compaction_that_failed_keeps_the_context() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..3 {
            c.read(json!({"path": "c.rs"}), (0, 9), &output(1000));
            let details = json!({"error": {"code": "invalid_compaction_summary"}});
            c.entry(
                "checkpoint",
                json!({"kind": "compaction", "details": details}),
            );
        }
        c.say();
    });
    assert_eq!(m.finding(RuleId::ReRead).evidence[0].label, "read 3×");
}

#[test]
fn a_command_that_keeps_failing_is_a_retry_loop() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..3 {
            c.shell("make e2e", 2, 1, "error: connection refused");
            for state in [
                json!({"status": "failed", "error": {"code": "tool_denied", "message": "no"}}),
                json!({"status": "cancelled", "reason": "Turn interrupted"}),
            ] {
                c.tool("file_system.bash", json!({"command": "make all"}), 1, state);
            }
        }
        c.say();
    });
    let f = m.finding(RuleId::RetryLoop);
    assert_eq!(f.title, "Fix what makes `make e2e` fail");
    assert!(f.why.contains("connection refused"), "{}", f.why);
}

#[test]
fn a_command_is_timed_unless_the_user_was_asked() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..3 {
            c.shell("cargo test", 0, 100, "");
            let mut asked = shell_state(0, "");
            asked["approvalSource"] = json!("user");
            c.tool(
                "file_system.bash",
                json!({"command": "npm test"}),
                100,
                asked,
            );
            c.tool(
                "process.start",
                json!({"command": "npm run dev"}),
                100,
                shell_state(0, ""),
            );
        }
        c.say();
    });
    let f = m.finding(RuleId::SlowCommand);
    assert_eq!(f.title, "Run less with `cargo test`");
    assert_eq!(f.evidence[0].label, "ran 3×, 100s each");
}

#[test]
fn a_subagent_counts_with_its_parent_and_a_fork_alone() {
    let m = Machine::new();
    let parent = {
        let mut c = Chat::new(1, &m.project());
        c.say().save(m.home.path());
        c.id
    };
    let mut child = Chat::new(2, &m.project());
    child.state["parentSessionId"] = json!(parent);
    child.say().save(m.home.path());
    assert_eq!(m.only().sessions, 1);
    let mut fork = Chat::new(3, &m.project());
    fork.state["parentSessionId"] = json!(parent);
    fork.entries[0]["id"] = json!("imported-1");
    fork.say().save(m.home.path());
    assert_eq!(m.only().sessions, 2);
}

#[test]
fn compressed_chunks_moved_stores_and_unknown_formats() {
    let m = Machine::new();
    let home = m.home.path();
    let mut c = Chat::new(1, &m.project());
    let dir = c.say().save(home);
    let plain = dir.join(format!("chunks/{}.json", "b".repeat(64)));
    let mut gz = GzEncoder::new(vec![], Compression::default());
    gz.write_all(&fs::read(&plain).unwrap()).unwrap();
    fs::write(plain.with_extension("json.gz"), gz.finish().unwrap()).unwrap();
    fs::remove_file(plain).unwrap();
    // The folder that a setting names.
    let moved = home.join("elsewhere/unified").join(&c.id);
    fs::create_dir_all(moved.parent().unwrap()).unwrap();
    fs::rename(&dir, moved).unwrap();
    write(
        &home.join(".vibe/config.toml"),
        "[session_logging]\nsave_dir = \"~/elsewhere\"\n",
    );
    let vib = m.source(HarnessId::Vib);
    assert!(vib.supported);
    assert_eq!((vib.sessions, vib.problems.len()), (1, 0));

    for (n, more) in [
        (2, json!({"store_format_minor": 13})),
        (3, json!({"layout": "log"})),
    ] {
        let mut c = Chat::new(n, &m.project());
        c.say().save(home);
        c.point(home, more);
    }
    let vib = m.source(HarnessId::Vib);
    assert_eq!(vib.sessions, 1);
    assert_eq!(vib.problems.len(), 2, "{:?}", vib.problems);
    assert!(vib
        .problems
        .iter()
        .all(|p| p.starts_with("unknown format: store")));
}

#[test]
fn sessions_of_version_2_are_read_too() {
    let m = Machine::new();
    m.price(MODEL);
    for n in [1, 2] {
        let dir = m.home.path().join(format!(
            ".vibe/logs/session/session_20261209_120000_0000000{n}"
        ));
        let meta = json!({"session_id": format!("s{n}"), "start_time": "2026-12-09T12:00:00+00:00",
            "end_time": "2026-12-09T12:10:00+00:00", "title": "old",
            "environment": {"working_directory": m.project()}, "config": {"active_model": MODEL},
            "stats": {"session_prompt_tokens": 3_000, "session_cached_tokens": 1_000,
                "session_completion_tokens": 100}});
        write(&dir.join("meta.json"), &meta.to_string());
        let mut lines = vec![json!({"role": "user", "content": "go", "message_id": "u"})];
        let mut call = |name: &str, args: serde_json::Value, text: String| {
            let id = format!("c{}", lines.len());
            lines.push(json!({"role": "assistant", "content": "", "message_id": format!("{n}{id}"),
                "tool_calls": [{"id": id, "function": {"name": name, "arguments": args.to_string()}}]}));
            lines.push(json!({"role": "tool", "tool_call_id": id, "name": name, "content": text}));
        };
        for _ in 0..3 {
            call("read_file", json!({"file_path": "a.rs"}), output(5000));
            call(
                "bash",
                json!({"command": "make e2e"}),
                "<tool_error>bash failed: connection refused</tool_error>".into(),
            );
            call(
                "bash",
                json!({"command": "make all"}),
                "<user_cancellation>Stopped</user_cancellation>".into(),
            );
        }
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        write(&dir.join("messages.jsonl"), &text);
    }
    // 2,000 fresh, 100 cached, 1,000 out, twice.
    assert_eq!(m.only().tokens, Some(6_200));
    assert_eq!(m.finding(RuleId::ReRead).title, "Stop re-reading a.rs");
    let f = m.finding(RuleId::RetryLoop);
    assert!(f.why.contains("connection refused"), "{}", f.why);
}

#[test]
fn searches_that_find_nothing_and_undone_edits_are_seen() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..5 {
            let state = json!({"status": "completed", "output": {"type": "success", "content": [],
                "structured_content": {"matches": "", "match_count": 0}}});
            c.tool("grep", json!({"pattern": "x"}), 1, state);
        }
        for (old, new) in [
            ("one", "two"),
            ("two", "one"),
            ("one", "two"),
            ("two", "one"),
        ] {
            let input = json!({"file_path": "a.rs", "old_string": old, "new_string": new});
            c.tool("file_system.edit", input, 1, json!({"status": "completed"}));
        }
        c.say();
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
        c.read(json!({"path": "long.rs"}), (0, 1800), &output(9000))
            .say();
    });
    assert_eq!(m.finding(RuleId::WholeRead).evidence[0].label, "1800 lines");
}
