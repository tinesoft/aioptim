//! What a fix changes in a file, as lines to show.

use std::path::PathBuf;

use diffy::Line;
use serde::Serialize;

use crate::redact::{redact, secrets, MARK};

/// One file that a fix or an undo changes.
#[derive(Debug, Clone, Serialize)]
pub struct FileDiff {
    /// As shown: relative to the project, or from the home folder.
    pub name: String,
    /// What is written: where `name` leads when it is a link.
    pub path: PathBuf,
    pub change: FileChange,
    /// With secrets redacted. The file itself keeps them.
    pub lines: Vec<DiffLine>,
    /// For an undo, what happens to edits made after the fix.
    pub later_edits: LaterEdits,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FileChange {
    Create,
    Edit,
    Delete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LaterEdits {
    /// There are none: the file is as the fix left it.
    None,
    /// They stay: only the fix is taken back.
    Kept,
    /// They touch the same lines, so restoring the backup drops them. The diff shows which.
    Lost,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "change", content = "line", rename_all = "lowercase")]
pub enum DiffLine {
    Same(String),
    Add(String),
    Remove(String),
    /// Unchanged lines were left out here.
    Skip,
}

pub(super) fn change(now: Option<&[u8]>, then: Option<&[u8]>) -> FileChange {
    match (now, then) {
        (None, _) => FileChange::Create,
        (_, None) => FileChange::Delete,
        _ => FileChange::Edit,
    }
}

pub(super) fn lines(now: Option<&[u8]>, then: Option<&[u8]>) -> Vec<DiffLine> {
    let text =
        |bytes: Option<&[u8]>| String::from_utf8_lossy(bytes.unwrap_or_default()).into_owned();
    let (now, then) = (text(now), text(then));
    let (old, new) = (shown(&now), shown(&then));
    let patch = diffy::create_patch(&now, &then);
    let mut out = vec![];
    // The next line of each side.
    let (mut a, mut b) = (0, 0);
    for hunk in patch.hunks() {
        let start = hunk.old_range().start().saturating_sub(1);
        if start > a {
            out.push(DiffLine::Skip);
        }
        a = start;
        b = hunk.new_range().start().saturating_sub(1).max(b);
        for line in hunk.lines() {
            match line {
                Line::Context(_) => {
                    out.push(DiffLine::Same(old[a].clone()));
                    a += 1;
                    b += 1;
                }
                Line::Delete(_) => {
                    out.push(DiffLine::Remove(old[a].clone()));
                    a += 1;
                }
                Line::Insert(_) => {
                    out.push(DiffLine::Add(new[b].clone()));
                    b += 1;
                }
            }
        }
    }
    if a < old.len() && !out.is_empty() {
        out.push(DiffLine::Skip);
    }
    out
}

/// The lines of a file without its secrets, one for each: a secret can span several, such as a
/// private key.
fn shown(text: &str) -> Vec<String> {
    let secrets = secrets(text);
    let mut at = 0;
    text.split_inclusive('\n')
        .map(|line| {
            let (start, end) = (at, at + line.len());
            at = end;
            let line = line.trim_end_matches(['\n', '\r']);
            let safe = redact(line);
            let hidden = secrets.iter().any(|s| s.start < end && s.end > start);
            if hidden && *safe == *line && !line.is_empty() {
                return MARK.to_owned();
            }
            safe.into_owned()
        })
        .collect()
}
