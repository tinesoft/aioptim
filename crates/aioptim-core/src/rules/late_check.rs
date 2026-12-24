//! Late check: a lint, format or type check fails right after a commit, with no edit in between.
//! The commit held the error, so a check on commit would have caught it.

use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;

use super::{Hit, RuleId, Timeline, Waste};
use crate::command;
use crate::model::{Outcome, ToolKind};

/// The check a CI log blames, as `command::Line` would name it.
fn blamed(log: &str) -> Option<&'static str> {
    static RES: OnceLock<Vec<(Regex, &str)>> = OnceLock::new();
    RES.get_or_init(|| {
        [
            (r"\bclippy\b", "cargo clippy"),
            (r"\b(rustfmt|cargo fmt)\b", "cargo fmt"),
            (r"\beslint\b", "eslint"),
            (r"\bprettier\b", "prettier"),
            (r"\berror TS\d+\b", "tsc"),
            (r"\bruff\b", "ruff check"),
            (r"\bmypy\b", "mypy"),
        ]
        .map(|(re, name)| (Regex::new(re).expect("a valid pattern"), name))
        .to_vec()
    })
    .iter()
    .find(|(re, _)| re.is_match(log))
    .map(|(_, name)| *name)
}

pub(super) fn detect(t: &Timeline, taken: &mut HashSet<usize>) -> Vec<Hit> {
    let mut found: BTreeMap<String, (usize, Waste, u64)> = BTreeMap::new();
    let mut committed = false;
    for (i, tool) in t.tools() {
        if tool.kind == ToolKind::Edit || !tool.changed.is_empty() {
            committed = false;
        }
        let Some(line) = t.line(i) else { continue };
        let commits = line.names.iter().any(|n| n == "git commit");
        let failed = tool.outcome == Outcome::Failed;
        if committed && failed && !commits {
            let ci = line.names.iter().any(|n| n.starts_with("gh "));
            let check = if ci {
                tool.error.as_deref().and_then(blamed).map(str::to_owned)
            } else {
                line.names.iter().find(|n| command::is_check(n)).cloned()
            };
            if let Some(check) = check {
                let (count, waste, ms) = found.entry(check).or_default();
                *count += 1;
                if taken.insert(i) {
                    waste.add(t.waste(i, tool.output_tokens));
                    *ms += tool.duration_ms();
                }
                // The same error seen again is not another one.
                committed = false;
            }
        }
        if commits && tool.outcome == Outcome::Ok {
            committed = true;
        }
    }
    found
        .into_iter()
        .map(|(check, (count, waste, ms))| Hit {
            waste,
            ms,
            ..Hit::new(
                RuleId::LateCheck,
                check,
                count,
                format!(
                    "failed after {count} commit{}",
                    if count == 1 { "" } else { "s" }
                ),
            )
        })
        .collect()
}
