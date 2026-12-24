//! What two or three hits of a session both count: the text a tool returned is also a part of the
//! context that a marathon carried along, or that a needless call sent again.
//!
//! All of it is read from the cache, once for each call. What enters the context, and what is
//! written to the cache again, is billed on top of that, so nothing else is counted twice.

use std::collections::{BTreeMap, HashMap};

use super::{Hit, RuleId, Timeline};
use crate::model::Event;

/// Tokens times calls that each of these hits counts.
#[derive(Debug)]
pub(crate) struct Overlap {
    /// Their places in the list of hits: 2 or 3.
    pub hits: Vec<usize>,
    pub carried: u64,
}

/// What two rules about the whole context say of one call: the hit, and tokens nobody else took.
#[derive(Default)]
struct Sent {
    /// The marathon carries what was there before the unrelated task.
    old: Option<(usize, u64)>,
    /// The call wasn't needed, so nor was any of its context.
    all: Option<(usize, u64)>,
}

/// Takes up to `tokens` from what is left.
fn take(from: &mut Option<(usize, u64)>, tokens: u64) -> Option<(usize, u64)> {
    let (hit, left) = from.as_mut()?;
    let taken = tokens.min(*left);
    *left -= taken;
    Some((*hit, taken))
}

pub(super) fn of(t: &Timeline, hits: &[Hit]) -> Vec<Overlap> {
    // By how many calls came before.
    let mut sent: HashMap<usize, Sent> = HashMap::new();
    // The first call of the marathon.
    let mut task = None;
    for (n, hit) in hits.iter().enumerate() {
        for &(i, tokens) in &hit.context {
            let call = t.calls_before[i];
            let sent = sent.entry(call).or_default();
            if hit.rule == RuleId::Marathon {
                task = task.or(Some(call));
                sent.old = Some((n, tokens));
            } else {
                sent.all = Some((n, tokens));
            }
        }
    }
    if sent.is_empty() {
        return vec![];
    }
    // A new session would send what the first call of this context did.
    let start = task.map(|task| {
        let replaced = |(i, e): (usize, &Event)| {
            let call = t.calls_before[i];
            (matches!(e, Event::Compaction { .. }) && call <= task).then_some(call)
        };
        t.events
            .iter()
            .enumerate()
            .filter_map(replaced)
            .next_back()
            .unwrap_or(0)
    });
    let mut shared: BTreeMap<Vec<usize>, u64> = BTreeMap::new();
    let mut add = |hits: Vec<usize>, tokens: u64| {
        if tokens > 0 {
            *shared.entry(hits).or_default() += tokens;
        }
    };
    for (n, hit) in hits.iter().enumerate() {
        for &(i, tokens) in &hit.text {
            let first = t.calls_before[i];
            let was_old = start < Some(first) && Some(first) < task;
            for call in first..first + t.sent(i) as usize {
                let Some(sent) = sent.get_mut(&call) else {
                    continue;
                };
                let old = take(&mut sent.old, if was_old { tokens } else { 0 });
                let all = take(&mut sent.all, tokens);
                let ((old_hit, old), (all_hit, all)) =
                    (old.unwrap_or_default(), all.unwrap_or_default());
                let both = old.min(all);
                add(vec![n, old_hit, all_hit], both);
                add(vec![n, old_hit], old - both);
                add(vec![n, all_hit], all - both);
            }
        }
    }
    for sent in sent.into_values() {
        if let (Some((old_hit, old)), Some((all_hit, all))) = (sent.old, sent.all) {
            add(vec![old_hit, all_hit], old.min(all));
        }
    }
    let overlap = |(hits, carried)| Overlap { hits, carried };
    shared.into_iter().map(overlap).collect()
}
