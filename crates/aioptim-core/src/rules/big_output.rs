//! Big output: one tool result is over 10k tokens. Whole-file reads are left to the
//! read rules, and so are commands that only show files or diffs: the model asked for that text.

use std::collections::{BTreeMap, HashSet};

use super::{Hit, RuleId, Timeline};
use crate::command;
use crate::model::{ToolCall, ToolKind};

const LIMIT: u64 = 10_000;
/// What a useful summary of the output would still cost.
const KEEP: u64 = 1_000;

/// What printed the output, and whether nothing else could have.
fn subject(tool: &ToolCall) -> Option<(String, bool)> {
    match tool.kind {
        ToolKind::Shell => tool.command.as_deref().and_then(command::printer),
        ToolKind::Search | ToolKind::Mcp | ToolKind::Other => Some((tool.name.clone(), true)),
        ToolKind::Read | ToolKind::Edit | ToolKind::Subagent => None,
    }
}

pub(super) fn detect(t: &Timeline, taken: &mut HashSet<usize>) -> Vec<Hit> {
    let mut found: BTreeMap<String, (usize, u64, Vec<_>, bool, bool)> = BTreeMap::new();
    for (i, tool) in t.tools() {
        if tool.output_tokens <= LIMIT || taken.contains(&i) {
            continue;
        }
        let Some((subject, alone)) = subject(tool) else {
            continue;
        };
        taken.insert(i);
        let (count, largest, text, shared, asked) = found.entry(subject).or_default();
        *count += 1;
        *shared |= !alone;
        *asked |= matches!(tool.kind, ToolKind::Mcp | ToolKind::Other);
        *largest = (*largest).max(tool.output_tokens);
        text.push((i, tool.output_tokens - KEEP));
    }
    found
        .into_iter()
        .map(|(subject, (count, largest, text, shared, asked))| {
            let label = if count == 1 {
                format!("{}k tokens", largest / 1000)
            } else {
                format!("{count}×, up to {}k tokens", largest / 1000)
            };
            Hit {
                shared,
                text,
                // Not a command: its output can't be sent to a file.
                detail: asked.then(|| "tool".to_owned()),
                ..Hit::new(RuleId::BigOutput, subject, count, label)
            }
        })
        .collect()
}
