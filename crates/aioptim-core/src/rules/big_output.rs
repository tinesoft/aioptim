//! Big output: one tool result is over 10k tokens. Whole-file reads are left to the
//! read rules, and so are commands that only show files or diffs: the model asked for that text.

use std::collections::{BTreeMap, HashSet};

use super::{Hit, RuleId, Timeline, Waste};
use crate::command;
use crate::model::{ToolCall, ToolKind};

const LIMIT: u64 = 10_000;
/// What a useful summary of the output would still cost.
const KEEP: u64 = 1_000;

fn subject(tool: &ToolCall) -> Option<String> {
    match tool.kind {
        ToolKind::Shell => tool.command.as_deref().and_then(command::worker),
        ToolKind::Search | ToolKind::Mcp | ToolKind::Other => Some(tool.name.clone()),
        ToolKind::Read | ToolKind::Edit | ToolKind::Subagent => None,
    }
}

pub(super) fn detect(t: &Timeline, taken: &mut HashSet<usize>) -> Vec<Hit> {
    let mut found: BTreeMap<String, (u64, u64, Waste)> = BTreeMap::new();
    for (i, tool) in t.tools() {
        if tool.output_tokens <= LIMIT || taken.contains(&i) {
            continue;
        }
        let Some(subject) = subject(tool) else {
            continue;
        };
        taken.insert(i);
        let (count, largest, waste) = found.entry(subject).or_default();
        *count += 1;
        *largest = (*largest).max(tool.output_tokens);
        waste.add(t.waste(i, tool.output_tokens - KEEP));
    }
    found
        .into_iter()
        .map(|(subject, (count, largest, waste))| Hit {
            rule: RuleId::BigOutput,
            subject,
            count,
            waste,
            ms: 0,
            label: if count == 1 {
                format!("{}k tokens", largest / 1000)
            } else {
                format!("{count}×, up to {}k tokens", largest / 1000)
            },
            detail: None,
        })
        .collect()
}
