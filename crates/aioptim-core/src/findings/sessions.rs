//! The sessions that wasted the most, and what happened in them.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::Serialize;

use super::total::together;
use super::{
    by_project, clip, main_model, of_harnesses, short_id, weigh, Filter, Reader, Report, MAX_TITLE,
};
use crate::command::{self, Look};
use crate::db::{Db, SessionRow};
use crate::model::{Event, HarnessId, Outcome, Session, ToolCall, ToolKind};
use crate::prices::Prices;
use crate::redact::redact;
use crate::Result;

/// What one step of a session was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Activity {
    Search,
    Read,
    Edit,
    /// A tool call that failed, whatever it was for.
    Failed,
    /// A test, lint, format or type check.
    Test,
    /// A long wait for the user.
    Idle,
    /// Any other tool call.
    Other,
}

/// One session the user started, with its subagents.
#[derive(Debug, Clone, Serialize)]
pub struct SessionReport {
    pub harness: HarnessId,
    pub session: String,
    /// Empty when none is recorded.
    pub project: String,
    pub date: DateTime<Utc>,
    /// `None` when there is none, or when the harness has deleted the session.
    pub title: Option<String>,
    pub calls: u64,
    /// Weighted by price; `None` when not recorded.
    pub tokens: Option<u64>,
    /// The share its findings would have saved, 0 to 1: of its tokens, or of its active time when
    /// it records no tokens. `None` when neither says.
    pub avoidable: Option<f64>,
    /// The ids of the report's findings it shows, the one that wasted the most first.
    pub findings: Vec<String>,
    /// What happened, in order: each tool call, and each long wait for the user. Without its
    /// subagents. Empty when the harness has deleted the session.
    pub steps: Vec<Activity>,
}

/// A longer wait for the user's next prompt is a step.
const IDLE_MS: i64 = 5 * 60_000;

#[derive(Default)]
struct Sum<'a> {
    rows: Vec<&'a SessionRow>,
    calls: u64,
    tokens: Option<f64>,
    active_ms: u64,
    /// What its findings wasted together: weighted tokens and time.
    all_wasted: (f64, u64),
    /// The same by finding.
    wasted: HashMap<String, (f64, u64)>,
}

impl Sum<'_> {
    fn avoidable(&self) -> Option<f64> {
        let (tokens, ms) = self.all_wasted;
        let share = match self.tokens {
            Some(all) if all > 0.0 => tokens / all,
            // Waste that can't be counted isn't no waste.
            _ if ms > 0 && self.active_ms > 0 => ms as f64 / self.active_ms as f64,
            _ => return None,
        };
        Some(share.min(1.0))
    }
}

pub(crate) fn sessions(
    db: &Db,
    prices: &Prices,
    filter: &Filter,
    report: &Report,
    limit: usize,
) -> Result<Vec<SessionReport>> {
    let shown: HashSet<&str> = report.findings().map(|f| f.id.as_str()).collect();
    let rows = db.sessions(filter.since)?;
    let rows = of_harnesses(&rows, filter);
    let mut sums: HashMap<(HarnessId, &str), Sum> = HashMap::new();
    for row in by_project(&rows, filter).into_values().flatten() {
        let sum = sums.entry((row.harness, &row.root)).or_default();
        sum.rows.push(row);
        sum.active_ms += row.active_ms;
        for (model, calls, usage) in &row.usage {
            sum.calls += calls;
            *sum.tokens.get_or_insert(0.0) += prices.weights(model).weigh(usage);
        }
        let weights = prices.weights(main_model(row));
        let counts = |subject| shown.contains(short_id(subject).as_str());
        let all = together(row, &weights, counts, 0.0);
        sum.all_wasted.0 += all.weighted;
        sum.all_wasted.1 += all.ms;
        for hit in &row.hits {
            let id = short_id(hit.subject);
            if shown.contains(id.as_str()) {
                let wasted = sum.wasted.entry(id).or_default();
                wasted.0 += weigh(&hit.waste, &weights);
                wasted.1 += hit.ms;
            }
        }
    }
    let mut sums: Vec<_> = sums
        .into_iter()
        .filter(|(_, s)| !s.wasted.is_empty())
        .collect();
    // By how much, not by share: a short session can be all waste and cost nothing.
    sums.sort_by(|((_, a_id), a), ((_, b_id), b)| {
        let (a_wasted, b_wasted) = (a.all_wasted, b.all_wasted);
        b_wasted
            .0
            .total_cmp(&a_wasted.0)
            .then_with(|| b_wasted.1.cmp(&a_wasted.1))
            .then_with(|| a_id.cmp(b_id))
    });
    sums.truncate(limit);

    let mut reader = Reader::new(db);
    let own = |root: &str, sum: &Sum| -> usize {
        let at = sum.rows.iter().position(|r| r.session == root);
        at.unwrap_or(0)
    };
    reader.prefetch(sums.iter().map(|((_, root), s)| s.rows[own(root, s)]));
    let mut out = vec![];
    for ((harness, root), sum) in sums {
        let row = sum.rows[own(root, &sum)];
        // A subagent's title isn't the session's.
        let read = reader.session(row)?.filter(|(s, _)| s.key.id == root);
        let mut wasted: Vec<_> = sum.wasted.iter().collect();
        wasted.sort_by(|(a_id, a), (b_id, b)| {
            b.0.total_cmp(&a.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a_id.cmp(b_id))
        });
        out.push(SessionReport {
            harness,
            session: root.to_owned(),
            project: row.project.clone(),
            date: row.updated,
            title: read
                .and_then(|(s, _)| s.title.as_deref())
                .map(|t| clip(&redact(t), MAX_TITLE)),
            calls: sum.calls,
            tokens: sum.tokens.map(|t| t as u64),
            avoidable: sum.avoidable(),
            findings: wasted.into_iter().map(|(id, _)| id.clone()).collect(),
            steps: read.map(|(s, _)| steps(s)).unwrap_or_default(),
        });
    }
    Ok(out)
}

fn steps(session: &Session) -> Vec<Activity> {
    let mut out = vec![];
    let mut last: Option<DateTime<Utc>> = None;
    for event in &session.events {
        match event {
            Event::Prompt { ts: Some(ts), .. } => {
                if last.is_some_and(|last| (*ts - last).num_milliseconds() > IDLE_MS) {
                    out.push(Activity::Idle);
                }
            }
            Event::Tool(tool) => out.push(activity(tool)),
            _ => {}
        }
        last = last.max(event.ts());
    }
    out
}

fn activity(tool: &ToolCall) -> Activity {
    if tool.outcome == Outcome::Failed {
        return Activity::Failed;
    }
    match tool.kind {
        ToolKind::Read => Activity::Read,
        ToolKind::Search => Activity::Search,
        ToolKind::Edit => Activity::Edit,
        ToolKind::Shell => {
            let line = command::Line::read(tool.command.as_deref().unwrap_or(""));
            let tests = |name: &String| command::is_check(name) || command::is_test(name);
            match line.look {
                Some(Look::Search) => Activity::Search,
                Some(Look::Show) => Activity::Read,
                None if !tool.changed.is_empty() => Activity::Edit,
                None if line.names.iter().any(tests) => Activity::Test,
                None => Activity::Other,
            }
        }
        _ => Activity::Other,
    }
}
