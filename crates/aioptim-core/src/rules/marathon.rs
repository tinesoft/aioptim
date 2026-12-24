//! Marathon: over 150k tokens of context are carried into an unrelated task. Tasks are told
//! apart by their files: the user asks for something, and nothing touched after it was touched
//! before.

use std::collections::HashSet;

use super::{Hit, RuleId, Timeline, Waste};
use crate::model::{Event, ToolKind};

const MIN_CONTEXT: u64 = 150_000;

pub(super) const SUBJECT: &str = "unrelated task";

/// What was touched, and whether anything was changed.
#[derive(Default)]
struct Work<'a> {
    files: HashSet<&'a str>,
    changed: bool,
}

pub(super) fn detect(t: &Timeline) -> Vec<Hit> {
    let mut start = 0;
    for (end, event) in t.events.iter().enumerate() {
        if matches!(event, Event::Compaction { .. }) {
            if let Some(hit) = in_one_context(t, start, end) {
                return vec![hit];
            }
            start = end + 1;
        }
    }
    in_one_context(t, start, t.events.len())
        .into_iter()
        .collect()
}

fn work<'a>(t: &'a Timeline, from: usize, to: usize) -> Work<'a> {
    let mut out = Work::default();
    for i in from..to {
        if let Event::Tool(tool) = &t.events[i] {
            out.files.extend(t.touched(i).iter().map(String::as_str));
            out.changed |= tool.kind == ToolKind::Edit || !tool.changed.is_empty();
        }
    }
    out
}

/// The first such prompt between two compactions.
fn in_one_context(t: &Timeline, start: usize, end: usize) -> Option<Hit> {
    let mut first = None;
    let mut context = 0;
    for i in start..end {
        match &t.events[i] {
            Event::Call(call) => {
                context = call.usage.map_or(context, |u| u.context());
                first = first.or(Some(context).filter(|c| *c > 0));
            }
            Event::Prompt { .. } if context > MIN_CONTEXT => {
                let (before, after) = (work(t, start, i), work(t, i, end));
                if !(before.changed && after.changed)
                    || after.files.is_empty()
                    || !before.files.is_disjoint(&after.files)
                {
                    continue;
                }
                let calls = t.events[i..end]
                    .iter()
                    .filter(|e| matches!(e, Event::Call(_)))
                    .count();
                return Some(Hit {
                    waste: Waste {
                        // A new session would still load what the first call did.
                        carried: (context - first.unwrap_or(0).min(context)) * calls as u64,
                        ..Waste::default()
                    },
                    ..Hit::new(
                        RuleId::Marathon,
                        SUBJECT,
                        calls,
                        format!("{}k context", context / 1000),
                    )
                });
            }
            _ => {}
        }
    }
    None
}
