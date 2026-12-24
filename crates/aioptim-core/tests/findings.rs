//! What a report adds up to, across sessions, projects and scans.

mod common;

use std::fs;

use aioptim_core::{Aioptim, Filter, HarnessId, RuleId};
use common::rollout::Rollout;
use common::{last_30_days, now, output, snapshot, Machine, Transcript};
use serde_json::json;

fn looping(t: &mut Transcript) {
    t.read("a.rs", 5000)
        .read("a.rs", 5000)
        .read("a.rs", 5000)
        .calls(1);
}

#[test]
fn tokens_are_weighted_by_price_and_one_response_counts_once() {
    let m = Machine::new();
    let mut t = m.session("s1");
    let text = json!([{"type": "text", "text": "ok"}]);
    // Claude Code writes one line per block, repeating the usage.
    t.response("msg_1", (1000, 10, 20_000, 4000), text.clone())
        .response("msg_1", (1000, 200, 20_000, 4000), text);
    t.save(m.home.path());
    let p = m.only();
    // Opus 5.6: output costs 5 inputs, a cache read 0.05, a cache write 1.25.
    assert_eq!(p.tokens, Some(1000 + 200 * 5 + 1000 + 5000));
    assert_eq!(p.usd, Some(8000.0 * 4.0 / 1e6));
}

#[test]
fn one_hour_cache_writes_cost_more() {
    let m = Machine::new();
    let mut t = m.session("s1");
    t.record(json!({"type": "assistant", "message": {
        "id": "m", "role": "assistant", "model": "claude-opus-5-6", "content": [],
        "usage": {"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 3000,
            "cache_creation": {"ephemeral_5m_input_tokens": 1000, "ephemeral_1h_input_tokens": 2000}},
    }}));
    t.save(m.home.path());
    assert_eq!(m.only().tokens, Some(1250 + 4000));
}

#[test]
fn a_subagent_counts_with_its_parent() {
    let m = Machine::new();
    let mut parent = m.session("s1");
    parent.calls(1);
    parent.save(m.home.path());
    let mut agent = Transcript::new("agent-1", &m.project().join(".claude/worktrees/x"), 1);
    looping(&mut agent);
    agent.save_as_subagent(m.home.path(), &parent);
    let p = m.only();
    assert_eq!(p.sessions, 1);
    assert_eq!(p.path, m.project().display().to_string());
    // One session, but costly enough on its own.
    let f = m.finding(RuleId::ReRead);
    assert_eq!((f.sessions, f.evidence.len()), (1, 1));
}

#[test]
fn a_cheap_problem_in_one_session_is_not_shown() {
    let m = Machine::new();
    let mut t = m.session("s1");
    t.read("a.rs", 300).read("a.rs", 300).read("a.rs", 300);
    t.call_with((900_000, 0, 0, 0), json!([]));
    t.save(m.home.path());
    assert!(m.only().findings.is_empty());
}

#[test]
fn a_worktree_belongs_to_its_repo() {
    let m = Machine::new();
    for (id, dir) in [
        ("s1", m.project()),
        ("s2", m.project().join(".claude/worktrees/fix")),
    ] {
        let mut t = Transcript::new(id, &dir, 1);
        t.calls(1);
        t.save(m.home.path());
    }
    let report = m.report();
    assert_eq!(report.projects.len(), 1);
    assert_eq!(report.projects[0].sessions, 2);
}

#[test]
fn a_copied_session_counts_its_tokens_once() {
    let m = Machine::new();
    let mut t = m.session("s1");
    looping(&mut t);
    let original = t.save(m.home.path());
    let alone = m.only().tokens.unwrap();

    // A fork repeats the first session's responses, then goes on.
    let mut fork = m.session("s2");
    fork.call();
    let text = fs::read_to_string(&original).unwrap() + &fork.text();
    fs::write(original.with_file_name("s2.jsonl"), text).unwrap();
    let p = m.only();
    assert_eq!(p.sessions, 2);
    assert_eq!(p.tokens, Some(alone + 1250 + 500));
    assert_eq!(m.finding(RuleId::ReRead).sessions, 1);
}

#[test]
fn a_call_belongs_to_one_finding_only() {
    let m = Machine::new();
    m.twice(|t| {
        // Big, slow and failing in a loop, all at once.
        for _ in 0..4 {
            t.fail(
                "make e2e",
                100,
                &format!("error: refused\n{}", output(12_000)),
            );
        }
        t.calls(1);
    });
    let findings = m.only().findings;
    let rules: Vec<_> = findings.iter().map(|f| f.rule).collect();
    assert_eq!(rules, [RuleId::RetryLoop, RuleId::BigOutput]);
    let shares: f64 = findings.iter().filter_map(|f| f.saving.token_share).sum();
    assert!(shares <= 1.0, "{shares}");
    assert_eq!(findings[1].evidence[0].label, "12k tokens");
}

#[test]
fn numbers_outlive_the_session_and_unchanged_files_are_not_read_again() {
    let m = Machine::new();
    m.twice(looping);
    let mut core = Aioptim::open(m.env()).unwrap();
    assert_eq!(core.scan(&mut |_| {}).unwrap().read, 2);
    assert_eq!(core.scan(&mut |_| {}).unwrap().read, 0);
    let before = core.findings(&last_30_days()).unwrap().projects.remove(0);
    drop(core);

    // Claude Code deletes old transcripts.
    fs::remove_dir_all(m.home.path().join(".claude")).unwrap();
    let after = m.only();
    assert_eq!((after.tokens, after.sessions), (before.tokens, 2));
    // Without a session to show, there is no finding.
    assert!(after.findings.is_empty());
}

#[test]
fn numbers_outlive_a_file_that_cannot_be_read_any_more() {
    let m = Machine::new();
    let path = m.session("s1").calls(2).save(m.home.path());
    let before = m.only().tokens;
    // Damaged, emptied, and written in a format this version doesn't know.
    for text in ["not json\n", "", "{\"v\": 9, \"kind\": \"turn\"}\n"] {
        fs::write(&path, text).unwrap();
        let p = m.only();
        assert_eq!((p.tokens, p.sessions), (before, 1), "{text:?}");
    }
    // Readable again: the new numbers replace the old ones.
    m.session("s1").calls(1).save(m.home.path());
    assert!(m.only().tokens < before);
}

#[test]
fn a_session_that_grew_replaces_its_old_numbers() {
    let m = Machine::new();
    let mut t = m.session("s1");
    t.calls(1).save(m.home.path());
    let first = m.only().tokens.unwrap();
    t.calls(1).save(m.home.path());
    let p = m.only();
    assert_eq!(p.sessions, 1);
    assert_eq!(p.tokens, Some(first + 1250 + 500 + 50));
}

#[test]
fn filters_narrow_by_time_project_and_harness() {
    let m = Machine::new();
    let nested = m.project().join("packages/ui");
    for (id, dir, days) in [
        ("new", m.project(), 1),
        ("old", m.project(), 40),
        ("ui", nested.clone(), 1),
    ] {
        let mut t = Transcript::new(id, &dir, days);
        t.calls(1);
        t.save(m.home.path());
    }
    let core = m.open();
    let sessions = |f: Filter| -> Vec<u32> {
        let r = core.findings(&f).unwrap();
        r.projects.iter().map(|p| p.sessions).collect()
    };
    assert_eq!(sessions(last_30_days()), [1, 1]);
    assert_eq!(sessions(Filter::default()), [2, 1]);
    let of = |p| Filter {
        project: Some(p),
        ..Filter::default()
    };
    assert_eq!(sessions(of(m.project())), [2, 1]);
    assert_eq!(sessions(of(nested.clone())), [1]);
    assert_eq!(sessions(of(m.project().join("src"))), [2]);
    assert!(sessions(of(m.home.path().join("code/other"))).is_empty());
    let codex = Filter {
        harnesses: vec![HarnessId::Cdx],
        ..Filter::default()
    };
    assert!(sessions(codex).is_empty());
}

#[test]
fn a_subscription_shows_no_dollars_and_the_config_sets_prices() {
    let m = Machine::new();
    let mut t = m.session("s1");
    t.model("my-model").call_with((1000, 0, 0, 0), json!([]));
    t.save(m.home.path());
    assert_eq!(m.only().usd, None);
    m.config("[prices.\"my-model\"]\ninput = 2.0\noutput = 8.0\n");
    assert_eq!(m.only().usd, Some(0.002));
    m.config("subscriptions = [\"cla\"]\n[prices.\"my-model\"]\ninput = 2.0\noutput = 8.0\n");
    assert_eq!(m.only().usd, None);
    assert_eq!(m.only().tokens, Some(1000));
}

#[test]
fn one_bad_setting_keeps_the_others() {
    let m = Machine::new();
    m.config("since_days = \"soon\"\nmin_sessions = 5\n");
    let core = m.open();
    assert_eq!(core.config().since_days, Some(30));
    assert_eq!(core.config().min_sessions, 5);
    assert_eq!(core.config().problems.len(), 1);
}

#[test]
fn secrets_never_reach_a_report_or_the_database() {
    let m = Machine::new();
    let secret = "sk-ant-api03-hJ7qX2vL9mRt4WbZhJ7qX2vL9mRt4WbZ";
    m.twice(|t| {
        t.prompt("x");
        for _ in 0..3 {
            t.fail("curl", 1, &format!("error: invalid key {secret}"));
        }
        t.bash(&format!("./run-{secret}"), 1, &output(11_000));
        t.calls(1);
    });
    let mut named = Transcript::new(&format!("use {secret}"), &m.project(), 1);
    looping(&mut named);
    named.save(m.home.path());
    let shown = serde_json::to_string(&m.report()).unwrap();
    assert!(shown.contains("…████████"), "{shown}");
    let text = shown.replace(&format!("\"session\":\"use {secret}\""), "");
    assert!(!text.contains("hJ7qX2vL9mRt4WbZ"), "{text}");
}

/// The body of a private key, which only its first line gives away.
const KEY_BODY: &str = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASC";

fn private_key() -> String {
    let body = format!("{KEY_BODY}\n").repeat(14);
    format!("-----BEGIN PRIVATE KEY-----\n{body}-----END PRIVATE KEY-----\n")
}

#[test]
fn a_secret_is_replaced_before_a_text_is_cut() {
    let m = Machine::new();
    let secret = "sk-ant-api03-hJ7qX2vL9mRt4WbZhJ7qX2vL9mRt4WbZ";
    let host = "x".repeat(125);
    m.twice(|t| {
        for _ in 0..3 {
            t.fail("deploy", 1, &format!("error: {host} {secret} is refused"));
        }
        t.calls(1);
        // A sentence ends at a dot, and a pasted block starts anywhere.
        t.prompt("Don't connect to postgres://shop:pq7.Zr91xKv@db with the staging database");
        t.calls(1);
    });
    for id in ["p1", "p2", "p3"] {
        let mut t = m.session(id);
        t.prompt(&private_key()).calls(1).save(m.home.path());
    }
    let shown = serde_json::to_string(&m.report()).unwrap();
    assert!(shown.contains("retry-loop") && shown.contains("repeated-correction"));
    for part in ["hJ7qX2", "pq7", KEY_BODY] {
        assert!(!shown.contains(part), "{part}: {shown}");
    }
}

#[test]
fn a_private_key_in_an_agent_file_is_in_no_part_of_a_fix() {
    let m = Machine::new();
    // The same lines in two files, and a long section with the key past the lines that are shown.
    let lines = "Run `npm run build` in `src/api` first.\n".repeat(16);
    let text = format!(
        "# Shop\n\n## Deploy with sk-ant-api03-hJ7qX2vL9mRt4WbZhJ7qX2vL9mRt4WbZ\n\n{lines}{}",
        private_key()
    );
    let filler = "Prices are in cents, and never in euros or dollars.\n".repeat(120);
    m.write("CLAUDE.md", &format!("{text}\n## Prices\n\n{filler}"));
    m.write(".claude/CLAUDE.md", &private_key());
    m.write("src/api/a.rs", "");
    m.times(10, |t| {
        t.edit("lib/b.rs").calls(1);
    });
    let findings = m.only().findings;
    let rules: Vec<_> = findings.iter().map(|f| f.rule).collect();
    assert!(rules.contains(&RuleId::Duplicate), "{rules:?}");
    assert!(rules.contains(&RuleId::Sprawl), "{rules:?}");
    let shown = serde_json::to_string(&findings).unwrap();
    for part in ["hJ7qX2", KEY_BODY] {
        assert!(!shown.contains(part), "{part}: {shown}");
    }
}

#[test]
fn a_change_with_a_secret_in_it_is_left_to_the_user() {
    let secret = "sk-ant-api03-hJ7qX2vL9mRt4WbZhJ7qX2vL9mRt4WbZ";
    let m = Machine::new();
    m.write(
        "CLAUDE.md",
        &format!("Main: `src/main.rs`, with key {secret}\n"),
    );
    m.write("crates/app/main.rs", "");
    m.twice(|t| {
        t.calls(1);
    });
    let fix = m.finding(RuleId::StaleLine).fix;
    // Written as it is shown, the change would replace the secret.
    assert!(fix.edits.is_empty());
    assert!(!format!("{fix:?}").contains("hJ7qX2vL9mRt4WbZ"), "{fix:?}");
    assert!(fix.brief.is_some());
}

#[test]
fn the_database_holds_no_session_text() {
    let m = Machine::new();
    m.twice(|t| {
        t.prompt("a very private sentence");
        for _ in 0..3 {
            t.fail("privatecommand", 1, "error: private failure");
        }
        t.read("privatefile.rs", 5000)
            .read("privatefile.rs", 5000)
            .read("privatefile.rs", 5000)
            .calls(1);
        t.prompt("Don't rename private helpers in privatefolder.");
        t.prompt(&"private pasted line\n".repeat(12)).calls(1);
        t.tool("mcp__privateserver__privatetool", json!({}), 1, "ok", false);
        t.tool("Skill", json!({"skill": "privateskill"}), 1, "ok", false);
        t.edit("privatefolder/privatefile.rs").calls(1);
    });
    assert_eq!(m.only().findings.len(), 3);
    for (path, _, bytes) in snapshot(m.data.path()) {
        let text = String::from_utf8_lossy(&bytes).to_lowercase();
        assert!(!text.contains("private"), "{}", path.display());
    }
}

#[test]
fn a_transcript_being_written_or_damaged_is_still_read() {
    let m = Machine::new();
    let mut t = m.session("s1");
    let path = t.calls(2).save(m.home.path());
    let whole = m.only().tokens;
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{text}{{\"type\": \"assist")).unwrap();
    assert_eq!(m.only().tokens, whole);
    assert!(m.open().sources().unwrap()[0].problems.is_empty());
    fs::write(&path, format!("not json\n{text}")).unwrap();
    assert_eq!(m.only().tokens, whole);
    let problems = &m.open().sources().unwrap()[0].problems;
    assert!(problems[0].starts_with("1 unreadable record (line 1"));
}

#[test]
fn sources_list_every_harness() {
    let m = Machine::new();
    m.twice(|t| {
        t.calls(1);
    });
    let sources = m.open().sources().unwrap();
    assert_eq!(sources.len(), 19);
    assert_eq!((sources[0].name, sources[0].sessions), ("Claude Code", 2));
    assert!(sources[1..].iter().all(|s| s.sessions == 0));
    let read: Vec<_> = sources.iter().filter(|s| s.supported).collect();
    let read: Vec<_> = read.iter().map(|s| s.name).collect();
    assert_eq!(
        read,
        [
            "Claude Code",
            "Codex CLI",
            "opencode",
            "Kilo Code",
            "Qwen Code",
            "goose",
            "Factory Droid",
            "Cline",
            "Continue",
            "Cursor",
            "Copilot VS Code",
            "Copilot CLI",
            "Grok Build",
            "Vibe",
            "Kiro",
            "Antigravity",
            "Zed",
            "Devin",
            "Aider"
        ]
    );
}

#[test]
fn findings_keep_their_id_and_reach_the_far_past() {
    let m = Machine::new();
    m.twice(looping);
    let id = m.finding(RuleId::ReRead).id;
    let mut t = Transcript::new("s3", &m.project(), 2);
    looping(&mut t);
    t.save(m.home.path());
    assert_eq!(m.finding(RuleId::ReRead).id, id);
    assert!(now() > m.finding(RuleId::ReRead).evidence[0].date);
}

#[test]
fn a_session_without_tokens_has_an_unknown_saving() {
    let m = Machine::new();
    for n in [1, 2] {
        let mut r = Rollout::new(n, &m.project());
        for _ in 0..3 {
            let id = r.ask("exec_command", json!({"cmd": "cat b.rs"}));
            let text = format!("Process exited with code 0\nOutput:\n{}", output(5000));
            r.answer(&id, &text);
        }
        r.say();
        r.save(m.home.path());
    }
    // Another harness records tokens in the same project.
    m.twice(looping);
    let all = m.findings(RuleId::ReRead);
    let saving = |file: &str| all.iter().find(|f| f.title.ends_with(file)).unwrap().saving;
    let unknown = saving("b.rs");
    assert_eq!(
        (unknown.tokens, unknown.token_share, unknown.usd),
        (None, None, None)
    );
    assert!(saving("a.rs").tokens.unwrap() > 0);
}
