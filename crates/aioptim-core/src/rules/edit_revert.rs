//! Edit and revert: a file goes back to an earlier version 2 or more times in a session, by an
//! edit that undoes another one or by Git.

use std::collections::{BTreeMap, HashSet};

use super::{Hit, RuleId, Timeline, Waste};
use crate::model::{Event, Outcome, Replaced, ToolKind};

const MIN_REVERTS: usize = 2;

#[derive(Default)]
struct File {
    /// Edits not undone yet.
    edits: Vec<(usize, Replaced)>,
    /// Changed since Git last put it back.
    dirty: bool,
    reverts: usize,
    /// The edits that were undone, and what undid them.
    lost: Vec<usize>,
}

pub(super) fn detect(t: &Timeline, taken: &mut HashSet<usize>) -> Vec<Hit> {
    let mut files: BTreeMap<&str, File> = BTreeMap::new();
    for (i, tool) in t.tools() {
        if tool.outcome != Outcome::Ok {
            continue;
        }
        if tool.kind == ToolKind::Edit {
            let Some(path) = t.touched(i).first() else {
                continue;
            };
            let f = files.entry(path).or_default();
            f.dirty = true;
            for r in &tool.replaced {
                let undoes = f
                    .edits
                    .iter()
                    .position(|(_, e)| e.before == r.after && e.after == r.before);
                match undoes {
                    Some(at) if r.before != r.after => {
                        let (edit, _) = f.edits.remove(at);
                        f.reverts += 1;
                        f.lost.extend([edit, i]);
                    }
                    _ => f.edits.push((i, *r)),
                }
            }
        }
        for path in t.line(i).map_or(&[][..], |l| &l.restored) {
            if let Some(f) = files.get_mut(path.as_str()).filter(|f| f.dirty) {
                f.dirty = false;
                f.reverts += 1;
                f.lost.extend(f.edits.drain(..).map(|(edit, _)| edit));
                f.lost.push(i);
            }
        }
    }
    files
        .into_iter()
        .filter(|(_, f)| f.reverts >= MIN_REVERTS)
        .map(|(path, f)| {
            let (mut waste, mut ms) = (Waste::default(), 0);
            for i in f.lost {
                if let (true, Event::Tool(tool)) = (taken.insert(i), &t.events[i]) {
                    waste.add(t.waste(i, tool.output_tokens));
                    ms += tool.duration_ms();
                }
            }
            Hit {
                waste,
                ms,
                ..Hit::new(
                    RuleId::EditRevert,
                    path,
                    f.reverts,
                    format!("{} reverts", f.reverts),
                )
            }
        })
        .collect()
}
