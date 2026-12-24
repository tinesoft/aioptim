//! Long search: 15 or more search and read calls come before the first edit. The subject is the
//! folder of that edit, so only sessions that end in the same folder make a finding.

use std::collections::HashSet;

use super::{Hit, RuleId, Timeline};
use crate::model::{Event, ToolKind};

const MIN_CALLS: usize = 15;

/// The file the tool at `i` changed, relative to the project.
pub(super) fn changed<'a>(t: &'a Timeline, i: usize) -> Option<&'a str> {
    let Event::Tool(tool) = &t.events[i] else {
        return None;
    };
    (tool.kind == ToolKind::Edit || !tool.changed.is_empty())
        .then(|| t.touched(i).first().map(String::as_str))
        .flatten()
}

/// Whether the tool at `i` searches or shows files.
pub(super) fn looks(t: &Timeline, i: usize) -> bool {
    matches!(&t.events[i], Event::Tool(tool) if match tool.kind {
        ToolKind::Read | ToolKind::Search => true,
        ToolKind::Shell => tool.changed.is_empty() && t.line(i).is_some_and(|l| l.look.is_some()),
        _ => false,
    })
}

pub(super) fn detect(t: &Timeline, taken: &mut HashSet<usize>) -> Vec<Hit> {
    let mut calls = vec![];
    let mut target = None;
    for (i, _) in t.tools() {
        target = changed(t, i);
        if target.is_some() {
            break;
        }
        if looks(t, i) {
            calls.push(i);
        }
    }
    // A pointer to the project's own folder would say nothing.
    let Some((folder, _)) = target.and_then(|f| f.rsplit_once('/')) else {
        return vec![];
    };
    if calls.len() < MIN_CALLS {
        return vec![];
    }
    let (mut text, mut ms) = (vec![], 0);
    for &i in &calls {
        // What was read in the folder was needed.
        let found = t.touched(i).iter().any(|p| p.starts_with(folder));
        if let (false, true, Event::Tool(tool)) = (found, !taken.contains(&i), &t.events[i]) {
            taken.insert(i);
            text.push((i, tool.output_tokens));
            ms += tool.duration_ms();
        }
    }
    let n = calls.len();
    vec![Hit {
        text,
        ms,
        ..Hit::new(
            RuleId::LongSearch,
            folder,
            n,
            format!("{n} calls before the first edit"),
        )
    }]
}
