//! Slow command: a command over 60 seconds runs 3 or more times in a session. Waiting for another
//! job is not slow work, and showing a file never is: the rest of the line took the time.

use std::collections::{BTreeMap, HashSet};

use super::{Hit, RuleId, Timeline, Waste};
use crate::command;
use crate::model::ToolKind;

const SLOW_MS: u64 = 60_000;
const MIN_RUNS: usize = 3;
/// Longer than any command may run: the time was spent waiting for the user's permission.
const WAITING_MS: u64 = 15 * 60_000;

pub(super) fn detect(t: &Timeline, taken: &mut HashSet<usize>) -> Vec<Hit> {
    let mut runs: BTreeMap<String, Vec<(usize, u64)>> = BTreeMap::new();
    for (i, tool) in t.tools() {
        // A `sleep` in the line is a pause, not work.
        let Some(slept) = tool.command.as_deref().and_then(command::sleep_ms) else {
            continue;
        };
        let ms = tool.duration_ms().saturating_sub(slept);
        if tool.kind != ToolKind::Shell || !(SLOW_MS..WAITING_MS).contains(&ms) {
            continue;
        }
        if let Some(key) = tool.command.as_deref().and_then(command::worker) {
            if !taken.contains(&i) {
                runs.entry(key).or_default().push((i, ms));
            }
        }
    }
    let mut hits = vec![];
    for (subject, at) in runs {
        if at.len() < MIN_RUNS {
            continue;
        }
        taken.extend(at.iter().map(|(i, _)| i));
        let total: u64 = at.iter().map(|(_, ms)| ms).sum();
        // One full run is still needed.
        let longest = at.iter().map(|(_, ms)| *ms).max().unwrap_or(0);
        hits.push(Hit {
            shared: true,
            rule: RuleId::SlowCommand,
            subject,
            count: at.len() as u64,
            waste: Waste::default(),
            ms: total - longest,
            label: format!(
                "ran {}×, {}s each",
                at.len(),
                total / at.len() as u64 / 1000
            ),
            detail: None,
        });
    }
    hits
}
