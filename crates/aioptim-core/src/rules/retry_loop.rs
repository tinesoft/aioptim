//! Retry loop: the same command fails 3 or more times with the same error, and nothing was
//! edited in between. With an edit in between it is a fix being tried, not a loop.

use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;

use super::{Hit, RuleId, Timeline, Waste};
use crate::command;
use crate::model::{Outcome, ToolKind};
use crate::redact::redact;

const MIN_FAILURES: usize = 3;

/// By command and error: the error as first seen, and where it happened.
type Runs = BTreeMap<(String, String), (String, Vec<usize>)>;

#[derive(Default)]
struct Found {
    failures: usize,
    waste: Waste,
    ms: u64,
    error: String,
}

pub(super) fn detect(t: &Timeline, taken: &mut HashSet<usize>) -> Vec<Hit> {
    let mut runs: Runs = BTreeMap::new();
    let mut found: BTreeMap<String, Found> = BTreeMap::new();
    let mut finish = |runs: &mut Runs| {
        for ((subject, _), (error, at)) in std::mem::take(runs) {
            if at.len() < MIN_FAILURES {
                continue;
            }
            let f = found.entry(subject).or_default();
            f.failures += at.len();
            if f.error.is_empty() {
                f.error = error;
            }
            // The first failure told the agent something. The rest did not.
            for &i in &at[1..] {
                if let crate::model::Event::Tool(tool) = &t.events[i] {
                    if taken.insert(i) {
                        f.waste.add(t.waste(i, tool.output_tokens));
                        f.ms += tool.duration_ms();
                    }
                }
            }
        }
    };
    for (i, tool) in t.tools() {
        if !tool.changed.is_empty() {
            finish(&mut runs);
        }
        match (tool.kind, tool.outcome) {
            (ToolKind::Edit, Outcome::Ok) => finish(&mut runs),
            (ToolKind::Shell, Outcome::Failed) => {
                let key = tool.command.as_deref().map(command::key);
                let error = tool.error.as_deref().and_then(signature);
                if let (Some(key), Some((same, line))) = (key.filter(|k| !k.is_empty()), error) {
                    let (_, at) = runs.entry((key, same)).or_insert((line, vec![]));
                    at.push(i);
                }
            }
            _ => {}
        }
    }
    finish(&mut runs);
    found
        .into_iter()
        .map(|(subject, f)| Hit {
            shared: false,
            rule: RuleId::RetryLoop,
            subject,
            count: f.failures as u64,
            waste: f.waste,
            ms: f.ms,
            label: format!("failed {}×", f.failures),
            detail: Some(f.error),
        })
        .collect()
}

/// The line that says what went wrong: without the parts that change on every run, to compare,
/// and as it is, to show: without secrets, because one that is cut isn't recognised any more. `None`
/// when the command only returned a non-zero exit code: `grep` finding nothing is not an error.
fn signature(text: &str) -> Option<(String, String)> {
    static RES: OnceLock<[Regex; 3]> = OnceLock::new();
    let [telling, vague, varying] = RES.get_or_init(|| {
        [
            r"(?i)error|fail|refused|denied|not found|no such|cannot|can't|unable|panicked|exception|fatal|invalid|missing|expired",
            r"(?i)^(error: )?(test failed|command failed|process (completed|exited)|could not compile|npm err!|elifecycle|exit code)",
            r"0x[0-9a-fA-F]+|\b[0-9a-f]{7,40}\b|\d+",
        ]
        .map(|re| Regex::new(re).expect("a valid pattern"))
    });
    let text = redact(text);
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("Exit code "))
        .collect();
    let line = lines
        .iter()
        .find(|l| telling.is_match(l) && !vague.is_match(l))
        .or_else(|| lines.iter().find(|l| telling.is_match(l)))
        .or(lines.first())?;
    let clip = |s: &str| s.chars().take(160).collect();
    Some((clip(&varying.replace_all(line, "#")), clip(line)))
}
