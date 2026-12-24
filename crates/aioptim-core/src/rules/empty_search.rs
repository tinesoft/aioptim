//! Empty search: 5 or more searches find nothing before the first edit. After it, a search that
//! finds nothing is often a check that a change is complete.

use std::collections::HashSet;

use super::long_search::changed;
use super::{Hit, RuleId, Timeline};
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
    let (mut context, mut ms) = (vec![], 0);
    for &i in &empty {
        let mine = taken.insert(i);
        // A result with nothing in it is small: the cost is one more call, with all its context.
        if let Some((at, call, true)) = t.asked_by(i) {
            context.push((at, call.usage.map_or(0, |u| u.context())));
        }
        if let (true, crate::model::Event::Tool(tool)) = (mine, &t.events[i]) {
            ms += tool.duration_ms();
        }
    }
    let n = empty.len();
    vec![Hit {
        context,
        ms,
        ..Hit::new(
            RuleId::EmptySearch,
            SUBJECT,
            n,
            format!("{n} found nothing"),
        )
    }]
}
