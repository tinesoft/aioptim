//! What several adapters need to read JSON stores.

use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::AdapterWarning;

/// The files and folders in `dir`, in name order.
pub(super) fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    out.sort();
    out
}

pub(super) fn str_at<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

pub(super) fn u64_at(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

pub(super) fn parse_ts(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// The first line that isn't blank: a session's title when it has no other.
pub(super) fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_owned)
}

/// The text of a message's or a result's content: a string, or blocks with a `text`.
pub(super) fn content_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|b| str_at(b, "text"))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Records that could not be read: how many, and what was wrong with the first.
#[derive(Default)]
pub(super) struct ParseErrors {
    count: u32,
    first: String,
}

impl ParseErrors {
    pub fn add(&mut self, what: impl FnOnce() -> String) {
        if self.count == 0 {
            self.first = what();
        }
        self.count += 1;
    }

    pub fn warning(self) -> Option<AdapterWarning> {
        (self.count > 0).then_some(AdapterWarning::ParseErrors {
            count: self.count,
            first: self.first,
        })
    }
}

/// Passes on each record of a JSONL text, and returns a warning about the bad ones.
pub(super) fn records(text: &str, mut each: impl FnMut(&Value)) -> Option<AdapterWarning> {
    let mut errors = ParseErrors::default();
    let complete = text.ends_with('\n');
    let mut lines = text.lines().enumerate().peekable();
    while let Some((n, line)) = lines.next() {
        if line.trim().is_empty() {
            continue;
        }
        // Records can be glued together on one line (`}{`).
        for value in serde_json::Deserializer::from_str(line).into_iter::<Value>() {
            match value {
                Ok(v) => each(&v),
                // The harness is still writing the last line.
                Err(_) if !complete && lines.peek().is_none() => break,
                Err(e) => {
                    errors.add(|| format!("line {}: {e}", n + 1));
                    break;
                }
            }
        }
    }
    errors.warning()
}
