//! What several adapters need to find and read stores.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use super::AdapterWarning;
use crate::model::Replaced;
use crate::Env;

/// The files and folders in `dir`, in name order.
pub(super) fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    out.sort();
    out
}

/// The XDG data folder. Many harnesses use it on every OS.
pub(super) fn xdg_data(env: &Env) -> PathBuf {
    env.var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| env.home().join(".local/share"))
}

/// The `globalStorage` folders of VS Code and the editors made from it, on every OS and on the
/// remote side of a connection. An extension keeps its data there, in a folder with its id.
pub(super) fn editor_storage(env: &Env) -> Vec<PathBuf> {
    const EDITORS: [&str; 6] = [
        "Code",
        "Code - Insiders",
        "VSCodium",
        "Cursor",
        "Windsurf",
        "Antigravity",
    ];
    const SERVERS: [&str; 5] = [
        ".vscode-server",
        ".vscode-server-insiders",
        ".vscodium-server",
        ".cursor-server",
        ".windsurf-server",
    ];
    let home = env.home();
    let folder = |var: &str, default: &str| env.var(var).map_or(home.join(default), PathBuf::from);
    let configs = [
        folder("XDG_CONFIG_HOME", ".config"),
        home.join("Library/Application Support"),
        folder("APPDATA", "AppData/Roaming"),
    ];
    let local = configs
        .iter()
        .flat_map(|config| EDITORS.map(|editor| config.join(editor)));
    let remote = SERVERS.map(|server| home.join(server).join("data"));
    local
        .chain(remote)
        .map(|data| data.join("User/globalStorage"))
        .collect()
}

/// Opens the snapshot copy of a database, and lists its tables. Opening aioptim's own copy for
/// writing lets SQLite replay its WAL.
pub(super) fn open_db(copy: &Path) -> rusqlite::Result<(HashSet<String>, Connection)> {
    let conn = Connection::open_with_flags(copy, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tables = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok((tables, conn))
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

/// The files a patch names.
pub(super) fn patched(patch: &str) -> impl Iterator<Item = &str> {
    patch.lines().filter_map(|l| {
        ["Add File: ", "Update File: ", "Delete File: ", "Move to: "]
            .iter()
            .find_map(|h| l.strip_prefix("*** ")?.strip_prefix(h))
            .map(str::trim)
    })
}

/// What each hunk of a patch replaces, without the lines around it.
pub(super) fn hunks(patch: &str) -> Vec<Replaced> {
    let mut out = vec![];
    let (mut old, mut new) = (String::new(), String::new());
    for line in patch.lines().chain(["@@"]) {
        if line.starts_with("@@") || line.starts_with("***") {
            if !(old.is_empty() && new.is_empty()) {
                out.push(Replaced::new(&old, &new));
            }
            old.clear();
            new.clear();
        } else if let Some(removed) = line.strip_prefix('-') {
            old.push_str(removed);
            old.push('\n');
        } else if let Some(added) = line.strip_prefix('+') {
            new.push_str(added);
            new.push('\n');
        }
    }
    out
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
