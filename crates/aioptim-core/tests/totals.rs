//! What several findings save together: each token and each second counts once.

mod common;

use aioptim_core::{Finding, ProjectReport, RuleId};
use common::{output, Machine};
use serde_json::json;

/// What reading a token from the cache costs, next to a fresh one.
const READ: f64 = 0.05;

fn of(p: &ProjectReport, rule: RuleId) -> &Finding {
    let found = p.findings.iter().find(|f| f.rule == rule);
    found.unwrap_or_else(|| {
        panic!(
            "{rule:?}: {:?}",
            p.findings
                .iter()
                .map(|f| (f.rule, &f.title, f.saving.tokens))
                .collect::<Vec<_>>()
        )
    })
}

/// The savings of these rules added up, as if they had nothing in common.
fn sum(p: &ProjectReport, rules: &[RuleId]) -> f64 {
    assert_eq!(p.findings.len(), rules.len(), "{:#?}", p.findings);
    let tokens = rules.iter().map(|r| of(p, *r).saving.tokens.unwrap());
    tokens.sum::<u64>() as f64
}

fn together(p: &ProjectReport) -> f64 {
    p.saving.tokens.unwrap() as f64
}

/// Rounding down each finding loses less than one token.
fn close(a: f64, b: f64) {
    assert!((a - b).abs() <= 3.0, "{a} is not {b}");
}

#[test]
fn a_marathon_carries_the_big_outputs_that_came_before_it() {
    let m = Machine::new();
    m.twice(|t| {
        t.edit("src/a.rs");
        for _ in 0..3 {
            t.bash("make all", 1, &output(60_000));
        }
        t.calls(1).prompt("now the docs").edit("docs/b.md").calls(3);
    });
    let p = m.only();
    let apart = sum(&p, &[RuleId::BigOutput, RuleId::Marathon]);
    // In 2 sessions, 4 calls after the prompt read 3 outputs again, 59k each without a summary.
    close(together(&p), apart - 2.0 * 4.0 * 3.0 * 59_000.0 * READ);
    let all = p.tokens.unwrap() as f64;
    assert!(together(&p) < all && p.saving.token_share.unwrap() < 1.0);
    assert_eq!(m.report().saving.tokens, p.saving.tokens);
}

#[test]
fn a_call_that_need_not_be_made_reads_no_big_output_again() {
    let m = Machine::new();
    m.twice(|t| {
        t.bash("make all", 1, &output(30_000)).calls(1);
        for file in ["a.rs", "b.rs", "c.rs", "d.rs"] {
            t.read(file, 300);
        }
        t.calls(1);
    });
    let p = m.only();
    let apart = sum(&p, &[RuleId::BigOutput, RuleId::SerialCalls]);
    // One response could have asked for the 4 files, so 3 calls go in each session.
    // Both fixes link to AGENTS.md: 5 tokens, sent with 7 calls.
    let link = 2.0 * 5.0 * (1.25 + 6.0 * READ);
    close(together(&p), apart - 2.0 * 3.0 * 29_000.0 * READ + link);
}

#[test]
fn a_cheaper_model_saves_its_share_of_what_is_left() {
    let m = Machine::new();
    m.times(5, |t| {
        t.bash("make all", 1, &output(30_000)).calls(2);
    });
    let p = m.only();
    let big = of(&p, RuleId::BigOutput).saving.token_share.unwrap();
    let cheaper = of(&p, RuleId::OversizedModel).saving.token_share.unwrap();
    let share = p.saving.token_share.unwrap();
    let want = big + (1.0 - big) * cheaper;
    assert!((share - want).abs() < 0.001, "{share} is not {want}");
}

#[test]
fn a_line_that_two_findings_remove_counts_once() {
    let m = Machine::new();
    // Five lines that both files have, one of which is stale.
    let same = "Ask before you add a dependency to the shop.\n\
                Money is stored in cents, and never as a float.\n\
                Every handler returns a typed error to its caller.\n\
                Dates are in UTC until they reach the screen.\n\
                The program starts in `src/main.rs`, and nowhere else.\n";
    m.write("CLAUDE.md", same);
    m.write(".claude/CLAUDE.md", same);
    m.write("crates/app/main.rs", "");
    m.twice(|t| {
        t.calls(4);
    });
    let p = m.only();
    let tokens = |f: &Finding| f.saving.tokens.unwrap() as f64;
    let all: f64 = p.findings.iter().map(tokens).sum();
    let twice = p.findings.iter().filter(|f| f.rule == RuleId::StaleLine);
    assert_eq!(
        twice.count(),
        2,
        "{:?}",
        p.findings
            .iter()
            .map(|f| (f.rule, &f.title, f.saving.tokens))
            .collect::<Vec<_>>()
    );
    let both = tokens(of(&p, RuleId::Duplicate));
    let stale = all - both;
    // The stale line of the file that stays is not in the other finding.
    close(together(&p), both + stale / 2.0);
}

#[test]
fn an_applied_or_dismissed_finding_is_not_in_the_total() {
    let m = Machine::new();
    m.write("CLAUDE.md", "# Shop\n");
    m.write("src/app.rs", "");
    m.twice(|t| {
        for _ in 0..3 {
            t.read("src/app.rs", 5000);
        }
        t.calls(2);
    });
    let core = m.open();
    let finding = m.finding(RuleId::ReRead);
    assert_eq!(m.only().saving.tokens, finding.saving.tokens);
    core.apply(&core.preview(&finding).unwrap(), common::now())
        .unwrap();
    let p = m.only();
    assert_eq!((p.saving.tokens, p.saving.ms), (Some(0), 0));
}

#[test]
fn time_never_adds_up_to_more_than_the_session_took() {
    let m = Machine::new();
    // Three slow commands side by side.
    m.twice(|t| {
        let ids = ["a", "b", "c"].map(|n| format!("{n}{}", t.text().len()));
        let ask = |id: &String| json!({"type": "tool_use", "id": id, "name": "Bash", "input": {"command": "cargo test"}});
        t.call_with((0, 10, 0, 1000), json!(ids.iter().map(ask).collect::<Vec<_>>()));
        t.wait(200);
        for id in &ids {
            t.record(json!({"type": "user", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": id, "content": "ok", "is_error": false}]}}));
        }
        t.calls(1);
    });
    let p = m.only();
    assert!(of(&p, RuleId::SlowCommand).saving.ms > p.active_ms / 2);
    assert!(p.saving.ms <= p.active_ms, "{p:#?}");
}
