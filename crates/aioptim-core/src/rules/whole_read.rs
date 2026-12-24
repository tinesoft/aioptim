//! Whole read: a file over 1,500 lines is read in one go. Reads of it that come later belong to
//! `re-read`.

use std::collections::{BTreeMap, HashSet};

use super::{Hit, RuleId, Timeline, Waste};
use crate::model::{LineRange, Outcome, ToolKind};

const MAX_LINES: u64 = 1_500;
/// What a search and the part it finds would still cost.
const KEEP: u64 = 1_000;

pub(super) fn detect(t: &Timeline, taken: &mut HashSet<usize>) -> Vec<Hit> {
    let mut found: BTreeMap<&str, (usize, u64, Waste)> = BTreeMap::new();
    for (i, tool) in t.tools() {
        let (ToolKind::Read, Outcome::Ok, Some(total)) =
            (tool.kind, tool.outcome, tool.total_lines)
        else {
            continue;
        };
        let read = match tool.range {
            LineRange::Whole => total,
            LineRange::Lines(from, to) => (to.min(total) + 1).saturating_sub(from),
        };
        let Some(file) = t.touched(i).first() else {
            continue;
        };
        if read <= MAX_LINES || tool.output_tokens <= KEEP || !taken.insert(i) {
            continue;
        }
        let (count, lines, waste) = found.entry(file).or_default();
        *count += 1;
        *lines = (*lines).max(total);
        waste.add(t.waste(i, tool.output_tokens - KEEP));
    }
    found
        .into_iter()
        .map(|(file, (count, lines, waste))| Hit {
            waste,
            ..Hit::new(RuleId::WholeRead, file, count, format!("{lines} lines"))
        })
        .collect()
}
