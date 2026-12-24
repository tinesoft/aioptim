//! What several adapters need to find and read stores.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use super::AdapterWarning;
use crate::model::{HarnessId, LineRange, Replaced, ToolCall, Usage};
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

/// The `User` folders of these editors, by the name each gives its data folder, on every OS.
pub(super) fn editor_users(env: &Env, editors: &[&str]) -> Vec<PathBuf> {
    let home = env.home();
    let folder = |var: &str, default: &str| env.var(var).map_or(home.join(default), PathBuf::from);
    let configs = [
        folder("XDG_CONFIG_HOME", ".config"),
        home.join("Library/Application Support"),
        folder("APPDATA", "AppData/Roaming"),
    ];
    let of = |config: &PathBuf| -> Vec<PathBuf> {
        let editors = editors.iter();
        editors.map(|e| config.join(e).join("User")).collect()
    };
    configs.iter().flat_map(of).collect()
}

/// The path in a URI, as the machine that has the folder writes it: `file:///code/shop`, or
/// `vscode-remote://wsl%2Bubuntu/code/shop`.
pub(super) fn uri_path(uri: &str) -> Option<PathBuf> {
    let (scheme, rest) = uri.split_once("://")?;
    if !matches!(scheme, "file" | "vscode-remote") {
        return None;
    }
    let (host, path) = rest.split_at(rest.find('/')?);
    let mut bytes = vec![];
    let mut left = path.as_bytes();
    while let Some((&byte, after)) = left.split_first() {
        let code = after.get(..2).filter(|_| byte == b'%');
        let code = code.and_then(|c| std::str::from_utf8(c).ok());
        match code.and_then(|c| u8::from_str_radix(c, 16).ok()) {
            Some(decoded) => {
                bytes.push(decoded);
                left = &after[2..];
            }
            None => {
                bytes.push(byte);
                left = after;
            }
        }
    }
    let path = String::from_utf8(bytes).ok()?;
    let path = match host {
        // Windows names the distribution first: `file://wsl.localhost/Ubuntu/home/me`.
        "wsl.localhost" | "wsl$" => &path[path[1..].find('/')? + 1..],
        // `/c:/code` on Windows.
        _ if path.as_bytes().get(2) == Some(&b':') => &path[1..],
        _ => &path,
    };
    Some(PathBuf::from(path))
}

/// The folder a `workspace.json` of an editor's `workspaceStorage` names. A window with several
/// folders has a file that lists them, and counts as the folder of that file.
pub(super) fn workspace_folder(storage: &Path) -> Option<PathBuf> {
    let text = fs::read(storage.join("workspace.json")).ok()?;
    let about: Value = serde_json::from_slice(&text).ok()?;
    match str_at(&about, "folder") {
        Some(folder) => uri_path(folder),
        None => uri_path(str_at(&about, "workspace")?)?
            .parent()
            .map(Path::to_owned),
    }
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
    let remote = SERVERS.map(|server| env.home().join(server).join("data/User"));
    editor_users(env, &EDITORS)
        .into_iter()
        .chain(remote)
        .map(|user| user.join("globalStorage"))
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

/// A time in milliseconds, which some editors write with a fraction.
pub(super) fn millis_at(v: &Value, key: &str) -> Option<DateTime<Utc>> {
    let ms = v.get(key)?.as_f64().filter(|ms| *ms > 0.0)?;
    DateTime::from_timestamp_millis(ms as i64)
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

/// Gives an edit the files its patch changes, and what it replaces.
pub(super) fn apply_patch(tool: &mut ToolCall, folder: &Path, patch: &str) {
    tool.changed = patched(patch).map(|f| folder.join(f)).collect();
    // A patch to several files doesn't say here which hunk is whose.
    if tool.changed.len() == 1 {
        tool.replaced = hunks(patch);
    }
}

/// The lines a read asked for, from the first and last number it gave.
pub(super) fn line_range(from: Option<u64>, to: Option<u64>) -> LineRange {
    match (from, to) {
        (None | Some(0 | 1), None) => LineRange::Whole,
        (from, to) => LineRange::Lines(from.unwrap_or(1), to.unwrap_or(u64::MAX)),
    }
}

/// An id for a call of a harness that records none. A fork copies the time and the tokens, so the
/// copy gets the same one.
pub(super) fn call_id(harness: HarnessId, ts: DateTime<Utc>, u: &Usage) -> String {
    format!(
        "{} {} {} {} {} {}",
        harness.code(),
        ts.timestamp_millis(),
        u.input,
        u.output,
        u.cache_read,
        u.cache_write
    )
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
