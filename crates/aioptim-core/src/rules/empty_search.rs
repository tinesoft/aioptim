//! Empty search: 5 or more searches find nothing before the first edit. After it, a search that
//! finds nothing is often a check that a change is complete.

use std::collections::HashSet;

use super::long_search::changed;
use super::{Hit, RuleId, Timeline, Waste};
use crate::command::Look;
use crate::model::ToolKind;

const MIN_SEARCHES: usize = 5;

pub(super) const SUBJECT: &str = "searches";

pub(super) fn detect(t: &Timeline, taken: &mut HashSet<usize>) -> Vec<Hit> {
    let empty: Vec<usize> = t
        .tools()
        .take_while(|(i, _)| changed(t, *i).is_none())
        .filter(|(i, tool)| {
            let search = tool.kind == ToolKind::Search
                || t.line(*i).is_some_and(|l| l.look == Some(Look::Search));
            search && tool.found_nothing
        })
        .map(|(i, _)| i)
        .collect();
    if empty.len() < MIN_SEARCHES {
        return vec![];
    }
    let (mut waste, mut ms) = (Waste::default(), 0);
    for &i in &empty {
        taken.insert(i);
        // A result with nothing in it is small: the cost is one more call, with all its context.
        if let Some((_, call, true)) = t.asked_by(i) {
            waste.carried += call.usage.map_or(0, |u| u.context());
        }
        if let crate::model::Event::Tool(tool) = &t.events[i] {
            ms += tool.duration_ms();
        }
    }
    let n = empty.len();
    vec![Hit {
        waste,
        ms,
        ..Hit::new(
            RuleId::EmptySearch,
            SUBJECT,
            n,
            format!("{n} found nothing"),
        )
    }]
}
