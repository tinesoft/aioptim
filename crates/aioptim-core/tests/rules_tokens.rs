//! The rules on tokens and cost that came after the first six: a case that fires, one just under
//! the limit and one that must stay silent for each.

mod common;

use aioptim_core::{Change, FixKind, Impact, RuleId};
use common::{output, write, Machine, Transcript};
use serde_json::json;

fn text() -> serde_json::Value {
    json!([{"type": "text", "text": "ok"}])
}

// ── whole read ───────────────────────────────────────────────────────────────

#[test]
fn a_file_over_1500_lines_read_whole_is_a_finding() {
    let m = Machine::new();
    m.twice(|t| {
        t.read_lines("i18n/en.json", 1501, 9000).calls(1);
    });
    let f = m.finding(RuleId::WholeRead);
    assert_eq!(f.title, "Search i18n/en.json instead of reading it whole");
    assert_eq!(f.evidence[0].label, "1501 lines");
    // 1,000 tokens stay for the part that is needed; the new line is 32 and
    // the link to AGENTS.md 5, sent with 2 calls.
    let saved = 2.0 * (8000.0 * 1.25 - 37.0 * 1.3);
    assert_eq!(f.saving.tokens, Some(saved as u64));
}

#[test]
fn a_file_of_1500_lines_or_a_part_of_a_longer_one_is_not() {
    let m = Machine::new();
    m.twice(|t| {
        t.read_lines("a.json", 1500, 9000);
        t.read("b.json", 9000)
            .result(json!({"type": "text", "file": {
            "startLine": 1, "numLines": 1500, "totalLines": 6000}}));
        t.calls(1);
    });
    assert!(m.findings(RuleId::WholeRead).is_empty());
}

// ── unused add-ons ───────────────────────────────────────────────────────────

const SERVERS: &str =
    r#"{"mcpServers": {"figma": {"command": "npx"}, "docs site": {"command": "npx"}}}"#;

fn offers_figma(t: &mut Transcript) {
    t.attachment(json!({"type": "deferred_tools_delta",
        "addedNames": ["mcp__figma__get_file", "mcp__docs_site__search"]}));
}

fn offers_and_calls(t: &mut Transcript) {
    offers_figma(t);
    t.calls(1);
}

#[test]
fn a_server_never_called_in_10_sessions_is_removed_from_its_config() {
    let m = Machine::new();
    m.write(".mcp.json", SERVERS);
    m.times(10, |t| {
        offers_figma(t);
        t.tool("mcp__docs_site__search", json!({}), 1, "found", false);
    });
    let f = m.finding(RuleId::UnusedMcp);
    assert_eq!(f.title, "Turn off the figma MCP server");
    assert!(!f.global && f.possible.is_none());
    assert_eq!((f.sessions, f.fix.kind), (10, FixKind::Config));
    assert_eq!(f.fix.edits.len(), 1);
    assert_eq!(f.fix.edits[0].file, ".mcp.json");
    let path = vec!["mcpServers".to_owned(), "figma".to_owned()];
    assert_eq!(f.fix.edits[0].change, Change::RemoveKey { path });
    // Its tools may load only when they are needed.
    assert_eq!(f.saving.tokens, None);
    assert_eq!(f.evidence[0].label, "0 calls");
}

#[test]
fn a_server_is_unused_only_after_10_sessions_that_loaded_it() {
    let m = Machine::new();
    m.write(".mcp.json", SERVERS);
    m.times(12, |t| {
        t.calls(1);
    });
    m.times(9, offers_and_calls);
    assert!(m.findings(RuleId::UnusedMcp).is_empty());
}

#[test]
fn a_server_used_by_a_subagent_is_used() {
    let m = Machine::new();
    m.write(
        ".mcp.json",
        r#"{"mcpServers": {"figma": {"command": "npx"}}}"#,
    );
    m.times(10, offers_and_calls);
    assert_eq!(m.findings(RuleId::UnusedMcp).len(), 1);
    let mut agent = m.session("agent-1");
    agent.tool("mcp__figma__get_file", json!({}), 1, "ok", false);
    agent.save_as_subagent(m.home.path(), &m.session("s1"));
    assert!(m.findings(RuleId::UnusedMcp).is_empty());
}

#[test]
fn without_a_record_of_what_was_loaded_an_unused_server_is_only_possible() {
    let m = Machine::new();
    m.write(".mcp.json", SERVERS);
    m.times(10, |t| {
        t.calls(1);
    });
    let f = m.finding(RuleId::UnusedMcp);
    assert_eq!(f.title, "Turn off 2 MCP servers nobody calls");
    assert!(f.possible.is_some());
}

#[test]
fn a_server_of_the_user_belongs_to_the_global_setup() {
    let m = Machine::new();
    write(&m.home.path().join(".claude.json"), SERVERS);
    m.times(6, offers_and_calls);
    for i in 0..5 {
        let dir = m.home.path().join("code/other");
        let mut t = Transcript::new(&format!("o{i}"), &dir, 1);
        offers_and_calls(&mut t);
        t.save(m.home.path());
    }
    let report = m.report();
    let of_projects = report.projects.iter().flat_map(|p| &p.findings);
    assert_eq!(
        of_projects.filter(|f| f.rule == RuleId::UnusedMcp).count(),
        0
    );
    let global = report.global.unwrap();
    assert_eq!(global.sessions, 11);
    let f = &global.findings[0];
    assert!(f.global && f.project.is_empty());
    assert_eq!(f.fix.target.as_deref(), Some("~/.claude.json"));
    let file = m.home.path().join(".claude.json").display().to_string();
    assert_eq!(f.fix.edits[0].file, file.replace('\\', "/"));
}

const SKILL: &str =
    "---\nname: release\ndescription: Cut a release of the shop and publish it.\n---\nSteps\n";

fn lists_release(t: &mut Transcript) {
    t.attachment(json!({"type": "skill_listing", "names": ["release", "review"]}));
    t.calls(1);
}

#[test]
fn a_skill_never_used_in_10_sessions_becomes_manual_only() {
    let m = Machine::new();
    m.write_user("skills/release/SKILL.md", SKILL);
    m.times(10, lists_release);
    let f = m.finding(RuleId::UnusedSkill);
    assert_eq!(f.title, "Make the release skill manual only");
    assert!(f.global);
    assert_eq!(
        f.fix.target.as_deref(),
        Some("~/.claude/skills/release/SKILL.md")
    );
    assert_eq!(
        f.fix.edits[0].change,
        Change::SetFrontMatter {
            key: "disable-model-invocation".into(),
            value: "true".into()
        }
    );
    assert!(f.saving.tokens.unwrap() > 0 && f.fix.always_loaded < 0);
}

#[test]
fn a_skill_with_9_sessions_already_manual_or_typed_by_the_user_is_fine() {
    let m = Machine::new();
    m.write_user("skills/release/SKILL.md", SKILL);
    m.times(9, lists_release);
    assert!(m.findings(RuleId::UnusedSkill).is_empty());

    m.times(12, lists_release);
    assert_eq!(m.findings(RuleId::UnusedSkill).len(), 1);
    let manual = SKILL.replace("name: release", "disable-model-invocation: true");
    m.write_user("skills/release/SKILL.md", &manual);
    assert!(m.findings(RuleId::UnusedSkill).is_empty());

    m.write_user("skills/release/SKILL.md", SKILL);
    let mut t = m.session("typed");
    t.prompt("<command-name>/release</command-name>").calls(1);
    t.save(m.home.path());
    assert!(m.findings(RuleId::UnusedSkill).is_empty());
}

// ── cache gap ────────────────────────────────────────────────────────────────

#[test]
fn a_cache_that_expires_before_the_next_prompt_is_a_gap() {
    let m = Machine::new();
    m.twice(|t| {
        t.call_with((0, 10, 0, 50_000), text());
        t.wait(301).prompt("and now?");
        t.wait(5).call_with((0, 10, 0, 51_000), text());
    });
    let f = m.finding(RuleId::CacheGap);
    assert_eq!(f.evidence[0].label, "1×, 50k tokens written again");
    assert_eq!(f.fix.kind, FixKind::Habit);
    assert!(f.fix.brief.is_none() && f.fix.edits.is_empty());
    assert_eq!(f.saving.tokens, Some((2.0 * 50_000.0 * 1.2) as u64));
    assert!(m.findings(RuleId::CacheBreak).is_empty());
}

#[test]
fn a_short_pause_a_long_command_and_another_agents_message_are_no_gap() {
    let m = Machine::new();
    m.twice(|t| {
        t.call_with((0, 10, 0, 50_000), text());
        t.wait(299).prompt("and now?");
        t.call_with((0, 10, 50_000, 100), text());
        t.bash("cargo test", 400, "ok");
        t.call_with((0, 10, 0, 52_000), text());
        t.wait(400)
            .prompt("<teammate-message teammate_id=\"lead\">go on</teammate-message>");
        t.call_with((0, 10, 0, 53_000), text());
    });
    assert!(m.findings(RuleId::CacheGap).is_empty());
}

// ── marathon ─────────────────────────────────────────────────────────────────

fn two_tasks(t: &mut Transcript, context: u64, second: &str) {
    t.call_with((0, 10, 0, 20_000), text());
    t.edit("src/billing.rs");
    t.call_with((0, 10, 0, context), text());
    t.prompt("something else");
    t.call_with((0, 10, context, 0), text());
    t.edit(second);
    t.call();
}

#[test]
fn over_150k_tokens_carried_into_another_task_are_a_finding() {
    let m = Machine::new();
    m.twice(|t| two_tasks(t, 150_001, "docs/charts.md"));
    let f = m.finding(RuleId::Marathon);
    assert_eq!(f.evidence[0].label, "150k context");
    assert_eq!(f.fix.kind, FixKind::Habit);
    assert!(f.possible.is_some());
    // 3 calls, each without the 20,000 tokens a new session would load too.
    assert_eq!(f.saving.tokens, Some((2.0 * 3.0 * 130_001.0 * 0.05) as u64));
}

#[test]
fn a_context_of_150k_or_a_task_on_the_same_file_is_no_marathon() {
    let m = Machine::new();
    m.twice(|t| two_tasks(t, 150_000, "docs/charts.md"));
    assert!(m.findings(RuleId::Marathon).is_empty());
    m.twice(|t| two_tasks(t, 180_000, "src/billing.rs"));
    assert!(m.findings(RuleId::Marathon).is_empty());
}

// ── oversized model ──────────────────────────────────────────────────────────

#[test]
fn short_simple_sessions_on_a_costly_model_are_possible_savings() {
    let m = Machine::new();
    m.times(5, |t| {
        t.calls(10);
    });
    let f = m.finding(RuleId::OversizedModel);
    assert_eq!(f.title, "Try claude-sonnet-5-6 for short sessions");
    assert!(f.possible.is_some());
    // Sonnet costs half as much.
    assert_eq!(f.saving.token_share, Some(0.5));
    assert_eq!(f.fix.kind, FixKind::Config);
    assert_eq!(
        f.fix.edits[0].change,
        Change::SetKey {
            path: vec!["model".into()],
            value: "claude-sonnet-5-6".into()
        }
    );
}

#[test]
fn four_sessions_longer_ones_and_a_cheap_model_are_fine() {
    let m = Machine::new();
    m.times(4, |t| {
        t.calls(10);
    });
    m.session("long").calls(11).save(m.home.path());
    assert!(m.findings(RuleId::OversizedModel).is_empty());

    let m = Machine::new();
    m.times(5, |t| {
        t.model("claude-haiku-5-5").calls(3);
    });
    assert!(m.findings(RuleId::OversizedModel).is_empty());
}

// ── costly subagent ──────────────────────────────────────────────────────────

/// A subagent that reads `tokens` after its first call and answers with `answer` tokens.
fn explorer(m: &Machine, n: usize, tokens: u64, answer: usize, work: Option<&str>) {
    let mut parent = m.session(&format!("p{n}"));
    parent.calls(1).save(m.home.path());
    let mut agent = m.session(&format!("agent-{n}"));
    agent.call_with((0, 0, 0, 20_000), text());
    if let Some(command) = work {
        agent.bash(command, 1, "ok");
    }
    let said = json!([{"type": "text", "text": output(answer)}]);
    agent.call_with((0, 0, 20_000, tokens), said);
    let path = agent.save_as_subagent(m.home.path(), &parent);
    write(
        &path.with_extension("meta.json"),
        r#"{"agentType": "Explore"}"#,
    );
}

#[test]
fn a_subagent_that_reads_over_20_times_what_it_returns_is_a_finding() {
    let m = Machine::new();
    for n in 0..2 {
        explorer(&m, n, 62_000, 3000, None);
    }
    let f = m.finding(RuleId::CostlySubagent);
    assert_eq!(f.title, "Give the `Explore` subagent a narrower task");
    assert_eq!(f.evidence[0].label, "62k tokens for 3000 returned");
    assert!(f.possible.is_some());
}

#[test]
fn a_subagent_at_20_times_or_one_that_works_is_fine() {
    let m = Machine::new();
    for n in 0..2 {
        explorer(&m, n, 60_000, 3000, None);
    }
    assert!(m.findings(RuleId::CostlySubagent).is_empty());
    for n in 0..2 {
        explorer(&m, n, 90_000, 100, Some("cargo test"));
    }
    assert!(m.findings(RuleId::CostlySubagent).is_empty());
}

#[test]
fn a_subagent_that_makes_a_web_page_short_is_fine() {
    let m = Machine::new();
    for n in 0..2 {
        let mut parent = m.session(&format!("p{n}"));
        parent.calls(1).save(m.home.path());
        let mut agent = m.session(&format!("agent-{n}"));
        agent.call_with((0, 0, 0, 20_000), text());
        agent.tool(
            "WebFetch",
            json!({"url": "https://x.dev"}),
            1,
            "page",
            false,
        );
        agent.call_with((0, 0, 20_000, 90_000), text());
        agent.save_as_subagent(m.home.path(), &parent);
    }
    assert!(m.findings(RuleId::CostlySubagent).is_empty());
}

#[test]
fn a_subagent_that_reads_what_its_parent_read_is_a_finding() {
    let reading = |files: &[&str]| {
        let m = Machine::new();
        for n in 0..2 {
            let mut parent = m.session(&format!("p{n}"));
            // The subagent works in a worktree of its own.
            let dir = m.project().join(".claude/worktrees/x");
            let mut agent = Transcript::new(&format!("agent-{n}"), &dir, 1);
            for file in ["a.rs", "b.rs", "c.rs"] {
                parent.read(file, 5000);
            }
            for file in files {
                agent.read(file, 5000);
            }
            parent.calls(1).save(m.home.path());
            agent.calls(1).save_as_subagent(m.home.path(), &parent);
        }
        m
    };
    let f = reading(&["a.rs", "b.rs", "c.rs"]).finding(RuleId::CostlySubagent);
    assert_eq!(f.title, "Pass on what was already read to subagents");
    assert_eq!(f.evidence[0].label, "3 files read twice");
    assert_eq!(f.impact, Impact::High);
    let m = reading(&["a.rs", "b.rs", "d.rs"]);
    assert!(m.findings(RuleId::CostlySubagent).is_empty());
}
