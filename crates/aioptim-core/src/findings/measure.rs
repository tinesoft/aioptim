//! Before and after: how often the problem of an applied fix happens in a session, in the 30
//! days before it and since. It shows a trend, not that the fix caused it.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;

use super::{short_id, Setting};
use crate::apply::Record;
use crate::db::{finding_hash, SessionRow};
use crate::fix::FixKind;
use crate::rules::RuleId;
use crate::Result;

/// How far back "before" goes.
const DAYS_BEFORE: i64 = 30;
/// Sessions it takes after a fix to say something.
pub const ENOUGH_SESSIONS: u32 = 10;
/// A smaller change of the rate is no change.
const MOVED: f64 = 0.2;
/// Values that a trend is cut down to, on each side.
const BARS: usize = 6;

/// A fix that was applied, or a habit the user took up, and whether it worked.
#[derive(Debug, Clone, Serialize)]
pub struct AppliedFix {
    /// What `aioptim undo` takes.
    pub id: String,
    /// The id of its finding.
    pub finding: String,
    pub rule: RuleId,
    /// Empty for a fix to the user's own setup.
    pub project: String,
    pub global: bool,
    pub kind: FixKind,
    /// The title of its finding.
    pub title: String,
    /// The files it changed, as shown. Empty for a habit.
    pub files: Vec<String>,
    pub always_loaded: i64,
    pub applied: DateTime<Utc>,
    /// How often the problem happened per session, in the 30 days before.
    pub before: f64,
    /// The same since; `None` while it is too early to say.
    pub after: Option<f64>,
    /// What `before` and `after` count, such as `re-reads`.
    pub unit: &'static str,
    pub sessions_before: u32,
    /// Sessions started since.
    pub sessions: u32,
    pub result: FixResult,
    /// The rate over time, the oldest first: up to 6 values, each the average of as many sessions.
    pub trend_before: Vec<f64>,
    pub trend_after: Vec<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FixResult {
    /// Fewer than [`ENOUGH_SESSIONS`] since the fix.
    TooEarly,
    /// The retro found the problem and no rule counts it, or no session from the 30 days before the
    /// fix shows it, so there is nothing to compare with.
    NotMeasured,
    /// The rate fell by 20% or more.
    Lower,
    NoChange,
    /// The rate rose by 20% or more.
    Higher,
}

impl AppliedFix {
    /// It was measured and didn't help, so its finding asks for another fix.
    pub fn failed(&self) -> bool {
        matches!(self.result, FixResult::NoChange | FixResult::Higher)
    }

    /// The same without what its title quotes from sessions.
    pub fn without_excerpts(mut self) -> AppliedFix {
        self.title = super::describe::without_quotes(self.rule, &self.title, "").0;
        self
    }

    /// It wrote a line for the model to follow, which the model can ignore.
    pub(super) fn is_line(&self) -> bool {
        matches!(self.kind, FixKind::Rule | FixKind::Pointer) && !self.files.is_empty()
    }
}

/// The oldest session that `records` need.
pub(super) fn oldest(records: &[Record]) -> Option<DateTime<Utc>> {
    let first = records.iter().map(|r| r.applied).min()?;
    Some(first - Duration::days(DAYS_BEFORE))
}

/// One session the user started, with its subagents.
struct Whole {
    started: DateTime<Utc>,
    updated: DateTime<Utc>,
    count: u64,
}

/// Measures every record on `rows`, in the order of `records`.
pub(super) fn measure(
    setting: &Setting,
    records: Vec<Record>,
    rows: &[SessionRow],
) -> Result<Vec<AppliedFix>> {
    // What is wrong in a setup now, by project.
    let mut setups: HashMap<String, HashSet<String>> = HashMap::new();
    let mut out = vec![];
    for record in records {
        let about = &record.about;
        let mine: Vec<&SessionRow> = rows
            .iter()
            .filter(|r| about.global || r.project == about.project)
            .collect();
        let whole = sessions(setting, &record, &mine);
        let since = record.applied - Duration::days(DAYS_BEFORE);
        let (after, before): (Vec<&Whole>, Vec<&Whole>) = whole
            .iter()
            .filter(|w| w.updated >= since)
            .partition(|w| w.started >= record.applied);
        let mut early = (after.len() as u32) < ENOUGH_SESSIONS || about.rule.is_retro();
        let (rate_before, rate_after);
        let (mut trend_before, mut trend_after) = (vec![], vec![]);
        if about.rule.reads_setup() {
            // A setup has the problem in every session, until it is gone.
            rate_before = 1.0;
            let scope = setting.scope(&about.project, &mine, about.global, 1);
            early |= !about.global && scope.root.is_none(); // there is nothing left to read
            if !early && !setups.contains_key(&about.project) {
                let found = scope.setup_findings()?;
                let ids = found.into_iter().map(|f| f.finding.id).collect();
                setups.insert(about.project.clone(), ids);
            }
            let there = setups
                .get(&about.project)
                .is_some_and(|ids| ids.contains(&about.finding));
            rate_after = f64::from(u8::from(there));
        } else {
            rate_before = average(&before);
            rate_after = average(&after);
            trend_before = trend(&before);
            trend_after = trend(&after);
        }
        // Nothing before and nothing after isn't "no change": it says nothing about the fix.
        let unknown = before.is_empty() && !about.rule.reads_setup()
            || rate_before == 0.0 && (early || rate_after == 0.0);
        early |= unknown;
        out.push(AppliedFix {
            before: rate_before,
            after: (!early).then_some(rate_after),
            unit: unit(about.rule),
            sessions_before: before.len() as u32,
            sessions: after.len() as u32,
            result: if about.rule.is_retro() || unknown {
                FixResult::NotMeasured
            } else if early {
                FixResult::TooEarly
            } else {
                compare(rate_before, rate_after)
            },
            trend_before,
            trend_after,
            id: record.id,
            files: record.files.into_iter().map(|f| f.name).collect(),
            always_loaded: record.always_loaded,
            applied: record.applied,
            finding: record.about.finding,
            rule: record.about.rule,
            project: record.about.project,
            global: record.about.global,
            kind: record.about.kind,
            title: record.about.title,
        });
    }
    Ok(out)
}

/// The sessions the user started, the oldest first, and how often each shows the problem.
fn sessions(setting: &Setting, record: &Record, rows: &[&SessionRow]) -> Vec<Whole> {
    let about = &record.about;
    let is_it = |subject: i64| short_id(subject) == about.finding;
    let repeated = about.rule == RuleId::CostlySubagent
        && is_it(finding_hash(
            &about.project,
            about.rule,
            super::setup_rules::REPEATED_READS,
        ));
    let mut out: HashMap<_, Whole> = HashMap::new();
    for row in rows {
        let whole = out
            .entry((row.harness, row.root.as_str()))
            .or_insert(Whole {
                started: row.started,
                updated: row.updated,
                count: 0,
            });
        whole.started = whole.started.min(row.started);
        whole.updated = whole.updated.max(row.updated);
        whole.count += if repeated {
            u64::from(super::setup_rules::reads_again(setting.repeated, row.id).is_some())
        } else {
            let hits = row.hits.iter();
            hits.filter(|h| h.rule == about.rule && is_it(h.subject))
                .map(|h| h.count)
                .sum()
        };
    }
    let mut out: Vec<Whole> = out.into_values().collect();
    out.sort_by_key(|w| (w.started, w.updated, w.count));
    out
}

fn average(sessions: &[&Whole]) -> f64 {
    let total: u64 = sessions.iter().map(|w| w.count).sum();
    total as f64 / sessions.len().max(1) as f64
}

fn trend(sessions: &[&Whole]) -> Vec<f64> {
    let bars = sessions.len().min(BARS);
    (0..bars)
        .map(|n| {
            let at = |n| n * sessions.len() / bars;
            average(&sessions[at(n)..at(n + 1)])
        })
        .collect()
}

fn compare(before: f64, after: f64) -> FixResult {
    // Room for how a rate such as 0.8 is stored.
    const ROUND: f64 = 1e-9;
    let moved = before * MOVED - ROUND;
    if before == after {
        FixResult::NoChange
    } else if before - after >= moved {
        FixResult::Lower
    } else if after - before >= moved {
        FixResult::Higher
    } else {
        FixResult::NoChange
    }
}

/// What a rule counts in a session.
fn unit(rule: RuleId) -> &'static str {
    match rule {
        RuleId::ReRead => "re-reads",
        RuleId::SerialCalls => "reads",
        RuleId::BigOutput => "big outputs",
        RuleId::WholeRead => "whole reads",
        RuleId::CacheGap | RuleId::CacheBreak => "cache writes",
        RuleId::Marathon => "requests",
        RuleId::OversizedModel => "short sessions",
        RuleId::CostlySubagent => "subagents",
        RuleId::LongSearch => "searches and reads",
        RuleId::RetryLoop | RuleId::LateCheck => "failures",
        RuleId::EditRevert => "reverts",
        RuleId::EmptySearch => "empty searches",
        RuleId::SlowCommand => "slow runs",
        RuleId::ApprovalWait => "waits",
        RuleId::RepeatedCorrection => "corrections",
        RuleId::RepeatedContext => "pastes",
        // A problem of the setup is there or not. What a retro finds is not counted.
        RuleId::UnusedMcp
        | RuleId::UnusedSkill
        | RuleId::Sprawl
        | RuleId::Duplicate
        | RuleId::CachedLookup
        | RuleId::StaleLine
        | RuleId::BareProhibition
        | RuleId::UnreadPointer
        | RuleId::NoGuardrail
        | RuleId::BrokenGuardrail
        | RuleId::NoOp
        | RuleId::CodingStandard
        | RuleId::MissingAccess
        | RuleId::VagueStart => "times",
    }
}
