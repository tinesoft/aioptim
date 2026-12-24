//! Cache break and cache gap: most of the cached context is written again. It is a gap when the
//! cache expired while the user was away, and a break when it had not expired.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};

use super::{Hit, RuleId, Timeline, Waste};
use crate::model::{Call, Event};

/// A smaller context is cheap to write again.
const MIN_CONTEXT: u64 = 20_000;
/// How long the providers keep an unused cache.
const SHORT_CACHE_SECS: i64 = 5 * 60;
const LONG_CACHE_SECS: i64 = 60 * 60;

pub(super) const MODEL_CHANGE: &str = "model change";
pub(super) const NO_CAUSE: &str = "no recorded cause";
pub(super) const PAUSE: &str = "idle pause";

pub(super) fn detect(t: &Timeline) -> Vec<Hit> {
    let mut found: BTreeMap<(RuleId, &str), (u64, u64)> = BTreeMap::new();
    // The last call, and when it was sent: right after the event before it.
    let mut last: Option<(&Call, Option<DateTime<Utc>>)> = None;
    let mut before = None;
    let mut prompted = false;
    // The harness writes the context anew when it drops old results.
    let pruned: Vec<DateTime<Utc>> = t.tools().filter_map(|(_, tool)| tool.pruned).collect();
    for event in t.events {
        match event {
            // A cache lost while the user waits for a limit to reset is not theirs to fix.
            Event::Compaction { .. } | Event::LimitReached { .. } => last = None,
            Event::Call(call) => {
                last = last.filter(|(_, sent)| {
                    !pruned
                        .iter()
                        .any(|at| *sent <= Some(*at) && Some(*at) <= call.ts)
                });
                if let Some((cause, tokens)) =
                    last.and_then(|(prev, sent)| lost(prev, sent, call, prompted))
                {
                    let (count, sum) = found.entry(cause).or_default();
                    *count += 1;
                    *sum += tokens;
                }
                if call.usage.is_some() {
                    last = Some((call, before.or(call.ts)));
                    prompted = false;
                }
            }
            // Another agent's message is no pause of the user.
            Event::Prompt { text, .. } => prompted |= text.is_some(),
            Event::Tool(_) | Event::Total { .. } => {}
        }
        before = before.max(event.ts());
    }
    found
        .into_iter()
        .map(|((rule, cause), (count, tokens))| Hit {
            shared: false,
            rule,
            subject: cause.to_owned(),
            count,
            waste: Waste {
                rewritten: tokens,
                ..Waste::default()
            },
            ms: 0,
            label: format!("{count}×, {}k tokens written again", tokens / 1000),
            detail: None,
        })
        .collect()
}

/// Why and how much of `before`'s context `call` had to write again. The cache lives from when
/// `before` was sent, not from when its answer ended.
fn lost(
    before: &Call,
    sent: Option<DateTime<Utc>>,
    call: &Call,
    prompted: bool,
) -> Option<((RuleId, &'static str), u64)> {
    let (a, b) = (before.usage?, call.usage?);
    let context = a.context();
    if context < MIN_CONTEXT || b.cache_read * 2 >= context {
        return None;
    }
    // Without times there is no telling a break from an expired cache.
    let idle = (call.ts? - sent?).num_seconds();
    let kept = if a.cache_write_1h > 0 {
        LONG_CACHE_SECS
    } else {
        SHORT_CACHE_SECS
    };
    // Some providers fill the cache without charging for it, and bill the context as fresh input.
    let written = match b.cache_write + b.cache_write_1h {
        0 => b.input,
        n => n,
    };
    let tokens = (context - b.cache_read).min(written);
    let cause = if before.model != call.model && idle <= kept {
        (RuleId::CacheBreak, MODEL_CHANGE)
    } else if idle <= kept {
        (RuleId::CacheBreak, NO_CAUSE)
    } else if prompted {
        (RuleId::CacheGap, PAUSE)
    } else {
        return None; // a tool ran for longer than the cache lives
    };
    (tokens > 0).then_some((cause, tokens))
}
