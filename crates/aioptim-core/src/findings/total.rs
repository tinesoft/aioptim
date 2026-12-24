//! What several findings save together. Each token and each second counts once, whichever findings
//! claim it (ADR 0003).

use std::collections::{HashMap, HashSet};

use super::{add, dollars, main_model, weigh, Saving, Setting, Totals};
use crate::db::SessionRow;
use crate::prices::Weights;
use crate::rules::RuleId;

/// What a finding says could be saved, by session.
#[derive(Debug, Clone, Default)]
pub(crate) struct Claim {
    /// Hits: the session's row, and the subject.
    pub hits: Vec<(i64, i64)>,
    /// Text the session need not load, weighted.
    pub loaded: Vec<(i64, f64)>,
    /// The lines that text is, when it is in an agent file: the file, the number and the tokens.
    pub lines: Vec<(String, usize, u64)>,
    /// Files a subagent need not read again, weighted.
    pub read_again: Vec<(i64, f64)>,
    /// What the fix adds to the sessions, weighted. It is taken off already in `Finding::saving`.
    pub cost: f64,
    /// The same, for loading an `AGENTS.md` that was there. That is done once for every fix.
    pub link: f64,
}

/// What some hits of one session wasted together.
pub(super) struct Together {
    pub weighted: f64,
    pub ms: u64,
    /// Calls that need not have been made.
    calls: u64,
}

/// `counts` says which hits count, by their subject. `read_again` is `Claim::read_again`.
pub(super) fn together(
    row: &SessionRow,
    w: &Weights,
    counts: impl Fn(i64) -> bool,
    read_again: f64,
) -> Together {
    let mut out = Together {
        weighted: 0.0,
        ms: 0,
        calls: 0,
    };
    let (mut entered, mut subagent) = (0.0, read_again);
    for hit in row.hits.iter().filter(|h| counts(h.subject)) {
        out.ms += hit.ms;
        let weighted = weigh(&hit.waste, w);
        if hit.rule == RuleId::CostlySubagent {
            subagent = subagent.max(weighted);
            continue;
        }
        if matches!(hit.rule, RuleId::SerialCalls | RuleId::EmptySearch) {
            out.calls += hit.count;
        }
        out.weighted += weighted;
        entered += hit.waste.entered as f64 * w.write;
    }
    for (hits, carried) in &row.overlaps {
        let both = hits.iter().flatten().filter(|h| counts(**h)).count();
        out.weighted -= (both.saturating_sub(1) as u64 * carried) as f64 * w.read;
    }
    // Everything a subagent reads is more than it needs. The other hits took a part of that.
    out.weighted += (subagent - entered).max(0.0);
    out.ms = out.ms.min(row.active_ms);
    out
}

/// What these findings save together in `rows`, whose sums are `totals`.
pub(super) fn total<'a>(
    setting: &Setting,
    rows: &[&SessionRow],
    totals: &Totals,
    claims: impl Iterator<Item = &'a Claim>,
) -> Saving {
    let mut hits: HashSet<(i64, i64)> = HashSet::new();
    let mut loaded: HashMap<i64, f64> = HashMap::new();
    let mut read_again: HashMap<i64, f64> = HashMap::new();
    let mut lines = HashSet::new();
    let (mut cost, mut link) = (0.0, 0.0_f64);
    for claim in claims {
        hits.extend(&claim.hits);
        let all: u64 = claim.lines.iter().map(|(.., tokens)| tokens).sum();
        let new = claim.lines.iter();
        let new = new.filter(|(file, line, _)| lines.insert((file.as_str(), *line)));
        let new: u64 = new.map(|(.., tokens)| tokens).sum();
        let share = if all == 0 {
            1.0
        } else {
            new as f64 / all as f64
        };
        // A line that is gone needs no better text either.
        cost += claim.cost * share;
        link = link.max(claim.link);
        for (row, weighted) in &claim.loaded {
            *loaded.entry(*row).or_default() += weighted * share;
        }
        for (row, weighted) in &claim.read_again {
            *read_again.entry(*row).or_default() += weighted;
        }
    }
    let (mut weighted, mut usd, mut ms) = (0.0, None, 0);
    for row in rows {
        let model = main_model(row);
        let w = setting.prices.weights(model);
        let again = read_again.get(&row.id).copied().unwrap_or(0.0);
        let sum = together(row, &w, |hit| hits.contains(&(row.id, hit)), again);
        ms += sum.ms;
        let spent = row.usage.iter();
        let spent: f64 = spent
            .map(|(model, _, usage)| setting.prices.weights(model).weigh(usage))
            .sum();
        let mut saved = sum.weighted;
        if let Some(loaded) = loaded.get(&row.id) {
            // A call that isn't made loads nothing.
            let calls = row.calls().unwrap_or(1);
            let sent = w.write + (calls - 1) as f64 * w.read;
            let gone = sum.calls.min(calls) as f64 * w.read / sent.max(w.read);
            saved += loaded * (1.0 - gone).max(0.0);
        }
        saved = saved.min(spent);
        // A cheaper model saves its share of what is left.
        let simple = row.hits.iter().find(|h| h.rule == RuleId::OversizedModel);
        if let Some(cheaper) = simple
            .filter(|h| hits.contains(&(row.id, h.subject)))
            .and_then(|_| setting.cheaper(model))
        {
            saved += (spent - saved) * cheaper;
        }
        weighted += saved;
        add(
            &mut usd,
            dollars(row, model, saved, setting.config, setting.prices),
        );
    }
    let left = (weighted - cost - link).max(0.0);
    let share = |part: f64, all: f64| (all > 0.0).then(|| (part / all).min(1.0));
    Saving {
        tokens: totals.has_tokens.then_some(left as u64),
        usd: usd.map(|usd| {
            if weighted > 0.0 {
                usd * left / weighted
            } else {
                0.0
            }
        }),
        ms,
        token_share: share(left, totals.weighted).filter(|_| totals.has_tokens),
        time_share: share(ms as f64, totals.active_ms as f64),
    }
}
