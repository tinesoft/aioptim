//! Re-read: the same lines of a file are read 3 or more times, with no change in between.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};

use super::{Hit, RuleId, Timeline, Waste};
use crate::model::{Event, LineRange, Outcome, ToolKind};

const MIN_READS: u64 = 3;
/// A smaller result is a notice that the file is unchanged, or a file too small to matter.
const MIN_TOKENS: u64 = 200;

#[derive(Default)]
struct File {
    /// What is in the context now.
    known: Vec<(LineRange, Option<DateTime<Utc>>)>,
    /// Reads of the lines that were already there, since the file last changed.
    repeats: Vec<(usize, u64)>,
    /// The repeats of finished runs that were long enough.
    kept: Vec<(usize, u64)>,
    /// Reads in the longest run.
    longest: u64,
}

impl File {
    /// The file changed, or left the context: reading it again is no waste.
    fn reset(&mut self) {
        self.known.clear();
        let reads = self.repeats.len() as u64 + 1;
        if reads >= MIN_READS {
            self.longest = self.longest.max(reads);
            self.kept.append(&mut self.repeats);
        }
        self.repeats.clear();
    }
}

pub(super) fn detect(t: &Timeline, root: Option<&Path>, taken: &mut HashSet<usize>) -> Vec<Hit> {
    let mut files: BTreeMap<PathBuf, File> = BTreeMap::new();
    for (i, event) in t.events.iter().enumerate() {
        match event {
            Event::Compaction { .. } => files.values_mut().for_each(File::reset),
            Event::Tool(tool) => {
                for path in &tool.changed {
                    if let Some(f) = files.get_mut(path) {
                        f.reset();
                    }
                }
                let Some(path) = &tool.file else { continue };
                match tool.kind {
                    ToolKind::Edit => {
                        if let Some(f) = files.get_mut(path) {
                            f.reset();
                        }
                    }
                    ToolKind::Read
                        if tool.outcome == Outcome::Ok && tool.output_tokens >= MIN_TOKENS =>
                    {
                        let f = files.entry(path.clone()).or_default();
                        // What the harness has dropped by now has to be read again.
                        let kept = |pruned: Option<DateTime<Utc>>| {
                            pruned.is_none_or(|at| tool.started.is_some_and(|now| now < at))
                        };
                        if f.known
                            .iter()
                            .any(|(k, pruned)| k.covers(tool.range) && kept(*pruned))
                        {
                            f.repeats.push((i, tool.output_tokens));
                        } else {
                            f.known.push((tool.range, tool.pruned));
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    let mut hits = vec![];
    for (path, mut f) in files {
        f.reset();
        if f.kept.is_empty() {
            continue;
        }
        let mut waste = Waste::default();
        for &(i, tokens) in &f.kept {
            if taken.insert(i) {
                waste.add(t.waste(i, tokens));
            }
        }
        let shown = root
            .and_then(|r| path.strip_prefix(r).ok())
            .unwrap_or(&path);
        hits.push(Hit {
            shared: false,
            rule: RuleId::ReRead,
            subject: shown.display().to_string(),
            count: f.kept.len() as u64,
            waste,
            ms: 0,
            label: format!("read {}×", f.longest),
            detail: None,
        });
    }
    hits
}
