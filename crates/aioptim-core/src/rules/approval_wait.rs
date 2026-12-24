//! Approval wait: a command that can only read waits for the user's permission.

use std::collections::BTreeMap;

use super::{Hit, RuleId, Timeline};
use crate::command;
use crate::model::{Outcome, ToolKind};

/// A shorter wait is the harness checking the command, not the user.
const MIN_WAIT_MS: u64 = 10_000;

pub(super) fn detect(t: &Timeline) -> Vec<Hit> {
    let mut found: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    for (i, tool) in t.tools() {
        let waited = tool.waited_ms.unwrap_or(0);
        let harmless = t.line(i).is_some_and(|l| l.harmless);
        if tool.kind != ToolKind::Shell
            || tool.outcome == Outcome::Rejected
            || waited < MIN_WAIT_MS
            || !harmless
        {
            continue;
        }
        if let Some(line) = &tool.command {
            let (count, ms) = found.entry(command::key(line)).or_default();
            *count += 1;
            *ms += waited;
        }
    }
    found
        .into_iter()
        .map(|(subject, (count, ms))| Hit {
            ms,
            ..Hit::new(
                RuleId::ApprovalWait,
                subject,
                count,
                format!("waited {count}×, {}s in all", ms / 1000),
            )
        })
        .collect()
}
