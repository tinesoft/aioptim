//! Zed (`zed`): the SQLite database `threads/threads.db`, where each thread is one compressed JSON
//! text.
//!
//! See `.scratch/aioptim/research/harness-store-zed.md`. A thread has one sum for the tokens of all
//! its calls, and no times.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, Row};
use serde_json::Value;

use super::common::{open_db, parse_ts, str_at, u64_at, xdg_data, ParseErrors};
use super::{Adapter, AdapterWarning, ReadFile, StoreFile};
use crate::model::{
    estimate_tokens, Call, Event, HarnessId, LineRange, Outcome, Replaced, Session, SessionKey,
    ToolCall, ToolKind, Usage,
};
use crate::Env;

pub(crate) struct Zed;

/// The only version of a thread this reads. Zed rewrites an older one when the user goes on with it.
const VERSION: &str = "0.3.0";

/// The folders that can hold it: one for each OS.
fn roots(env: &Env) -> Vec<PathBuf> {
    let linux = match env.var("FLATPAK_XDG_DATA_HOME") {
        Some(data) => PathBuf::from(data),
        None => xdg_data(env),
    };
    let mut roots = vec![
        linux.join("zed/threads"),
        env.home().join("Library/Application Support/Zed/threads"),
    ];
    if let Some(windows) = env.var("LOCALAPPDATA") {
        roots.push(Path::new(windows).join("Zed/threads"));
    }
    roots
}

impl Adapter for Zed {
    fn harness(&self) -> HarnessId {
        HarnessId::Zed
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        roots(env)
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        roots(env)
            .into_iter()
            .map(|root| root.join("threads.db"))
            .filter(|db| db.is_file())
            .map(StoreFile::sqlite)
            .collect()
    }

    fn read(&self, file: &StoreFile, from: &Path, only: Option<&HashSet<&str>>) -> ReadFile {
        let (tables, conn) = match open_db(from) {
            Ok(opened) => opened,
            Err(e) => return ReadFile::unreadable(&file.path, e.to_string()),
        };
        let mut out = ReadFile::default();
        let mut unknown = |what: String| {
            out.warnings.push(AdapterWarning::UnknownFormat { what });
        };
        if !tables.contains("threads") {
            unknown("no thread table".to_owned());
            return out;
        }
        let mut errors = ParseErrors::default();
        let mut versions = BTreeSet::new();
        match read_threads(&conn, only, &mut errors, &mut versions) {
            Ok(sessions) => out.sessions = sessions,
            Err(e) => unknown(format!("thread table: {e}")),
        }
        if !versions.is_empty() {
            let versions: Vec<String> = versions.into_iter().collect();
            unknown(format!("threads of version {}", versions.join(", ")));
        }
        out.warnings.extend(errors.warning());
        out
    }
}

fn read_threads(
    conn: &Connection,
    only: Option<&HashSet<&str>>,
    errors: &mut ParseErrors,
    versions: &mut BTreeSet<String>,
) -> rusqlite::Result<Vec<Session>> {
    let known: HashSet<String> = conn
        .prepare("SELECT name FROM pragma_table_info('threads')")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    // Zed added these over time.
    let added = [
        "parent_id",
        "folder_paths",
        "folder_paths_order",
        "created_at",
    ];
    let added = added.map(|name| match known.contains(name) {
        true => name.to_owned(),
        false => format!("NULL AS {name}"),
    });
    let mut threads = conn.prepare(&format!(
        "SELECT id, summary, updated_at, data_type, data, {} FROM threads ORDER BY updated_at, id",
        added.join(", ")
    ))?;
    let mut sessions = vec![];
    let mut rows = threads.query([])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get("id")?;
        if only.is_some_and(|ids| !ids.contains(id.as_str())) {
            continue;
        }
        let thread = match thread(row)? {
            Ok(thread) => thread,
            Err(e) => {
                errors.add(|| format!("{id}: {e}"));
                continue;
            }
        };
        match str_at(&thread, "version") {
            Some(VERSION) => sessions.extend(session(id, row, &thread)?),
            other => {
                versions.insert(other.unwrap_or("unknown").to_owned());
            }
        }
    }
    Ok(sessions)
}

fn thread(row: &Row) -> rusqlite::Result<Result<Value, String>> {
    let data = row.get_ref("data")?.as_bytes()?;
    let kind: String = row.get("data_type")?;
    let json = match kind.as_str() {
        "zstd" => zstd::decode_all(data).map_err(|e| e.to_string()),
        "json" => Ok(data.to_vec()),
        other => Err(format!("unknown data type {other}")),
    };
    Ok(json.and_then(|json| serde_json::from_slice(&json).map_err(|e| e.to_string())))
}

fn session(id: String, row: &Row, thread: &Value) -> rusqlite::Result<Option<Session>> {
    let text = |name: &str| -> rusqlite::Result<Option<String>> {
        Ok(row
            .get::<_, Option<String>>(name)?
            .filter(|t| !t.is_empty()))
    };
    let updated = text("updated_at")?;
    let Some(updated) = updated
        .as_deref()
        .or_else(|| str_at(thread, "updated_at"))
        .and_then(parse_ts)
    else {
        return Ok(None);
    };
    let started = text("created_at")?.as_deref().and_then(parse_ts);
    let mut folders = folders(
        text("folder_paths")?.as_deref(),
        text("folder_paths_order")?.as_deref(),
    );
    if folders.is_empty() {
        let trees = thread.pointer("/initial_project_snapshot/worktree_snapshots");
        let trees = trees.and_then(Value::as_array).into_iter().flatten();
        folders = trees
            .filter_map(|t| str_at(t, "worktree_path").map(PathBuf::from))
            .collect();
    }
    let key = |id: String| SessionKey {
        harness: HarnessId::Zed,
        id,
    };
    let parent = text("parent_id")?;
    let (events, last_text) = events(thread, &folders, parent.is_some());
    Ok(Some(Session {
        key: key(id),
        title: text("summary")?,
        started: started.map_or(updated, |s| s.min(updated)),
        updated,
        subagent: None,
        returned_tokens: last_text.filter(|_| parent.is_some()),
        loaded: vec![],
        // Zed doesn't record which tools come from an MCP server.
        used: None,
        parent: parent.map(key),
        events,
        project: folders.into_iter().next(),
    }))
}

/// The folders open in the window, the first one first. Zed keeps them by name, and their places.
fn folders(paths: Option<&str>, order: Option<&str>) -> Vec<PathBuf> {
    let paths: Vec<PathBuf> = paths
        .unwrap_or_default()
        .split('\n')
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .collect();
    let order = order.unwrap_or_default().split(',');
    let order: Vec<usize> = order.filter_map(|n| n.parse().ok()).collect();
    if order.len() != paths.len() {
        return paths;
    }
    let mut placed: Vec<(usize, PathBuf)> = order.into_iter().zip(paths).collect();
    placed.sort();
    placed.into_iter().map(|(_, path)| path).collect()
}

/// What happened, and the size of the last text the model wrote.
fn events(thread: &Value, folders: &[PathBuf], subagent: bool) -> (Vec<Event>, Option<u64>) {
    let model = thread.pointer("/model/model").and_then(Value::as_str);
    let model = model.unwrap_or_default().to_owned();
    let mut events = vec![];
    let mut last_text = None;
    let messages = thread.get("messages").and_then(Value::as_array);
    for message in messages.into_iter().flatten() {
        if let Some(prompt) = message.get("User") {
            // Without the files the user added to it.
            let parts = prompt.get("content").and_then(Value::as_array);
            let texts = parts
                .into_iter()
                .flatten()
                .filter_map(|p| str_at(p, "Text"));
            let text = texts.collect::<Vec<_>>().join("\n");
            events.push(Event::Prompt {
                ts: None,
                text: (!subagent && !text.trim().is_empty()).then_some(text),
            });
        } else if message.get("Compaction").is_some() {
            events.push(Event::Compaction { ts: None });
        } else if let Some(answer) = message.get("Agent") {
            events.push(Event::Call(Call {
                model: model.clone(),
                ..Call::default()
            }));
            let results = answer.get("tool_results").unwrap_or(&Value::Null);
            let content = answer.get("content").and_then(Value::as_array);
            for ask in content.into_iter().flatten() {
                if let Some(text) = str_at(ask, "Text") {
                    last_text = Some(estimate_tokens(text));
                }
                if let Some(ask) = ask.get("ToolUse") {
                    let result = str_at(ask, "id").and_then(|id| results.get(id));
                    events.push(Event::Tool(tool(ask, result, folders)));
                }
            }
        }
    }
    // The sum of every call, with those of the messages the user took back since.
    let sum = thread.get("cumulative_token_usage").unwrap_or(&Value::Null);
    let usage = Usage {
        input: u64_at(sum, "input_tokens"),
        output: u64_at(sum, "output_tokens"),
        cache_read: u64_at(sum, "cache_read_input_tokens"),
        cache_write: u64_at(sum, "cache_creation_input_tokens"),
        cache_write_1h: 0,
    };
    if usage != Usage::default() {
        // Zed only keeps the last model that was chosen.
        events.push(Event::Total { model, usage });
    }
    (events, last_text)
}

/// A path starts with the name of the folder it is in: `shop/src/a.rs` for `/code/shop/src/a.rs`.
fn resolve(path: &str, folders: &[PathBuf]) -> PathBuf {
    let path = Path::new(path);
    let mut parts = path.components();
    let first = parts.next().map(|c| c.as_os_str());
    match folders.iter().find(|f| f.file_name() == first) {
        Some(folder) if !path.is_absolute() => folder.join(parts.as_path()),
        _ => folders.first().map_or(path.into(), |f| f.join(path)),
    }
}

fn tool(ask: &Value, result: Option<&Value>, folders: &[PathBuf]) -> ToolCall {
    let name = str_at(ask, "name").unwrap_or("tool");
    let input = ask.get("input").unwrap_or(&Value::Null);
    // Newer versions say whether the input is JSON.
    let input = match str_at(input, "type") {
        Some("json" | "text") => input.get("value").unwrap_or(input),
        _ => input,
    };
    let mut tool = ToolCall::new(name, kind(name));
    let path = |key: &str| str_at(input, key).map(|p| resolve(p, folders));
    match tool.kind {
        ToolKind::Shell => tool.command = str_at(input, "command").map(str::to_owned),
        ToolKind::Read | ToolKind::Edit => tool.file = path("path"),
        _ => {}
    }
    let number = |key: &str| input.get(key).and_then(Value::as_u64);
    if tool.kind == ToolKind::Read {
        tool.range = match (number("start_line"), number("end_line")) {
            (None | Some(0 | 1), None) => LineRange::Whole,
            (from, to) => LineRange::Lines(from.unwrap_or(1), to.unwrap_or(u64::MAX)),
        };
    }
    if tool.kind == ToolKind::Edit {
        let edits = input.get("edits").and_then(Value::as_array);
        let edits = edits.into_iter().flatten();
        tool.replaced = edits
            .filter_map(|e| {
                Some(Replaced::new(
                    str_at(e, "old_text")?,
                    str_at(e, "new_text")?,
                ))
            })
            .collect();
    }
    let Some(result) = result else {
        return tool;
    };
    let text = result_text(result.get("content"));
    tool.output_tokens = estimate_tokens(&text);
    tool.outcome = outcome(&tool, result.get("is_error") == Some(&true.into()), &text);
    if tool.outcome == Outcome::Ok && tool.kind == ToolKind::Edit {
        tool.changed = ["source_path", "destination_path"]
            .iter()
            .filter_map(|k| path(k))
            .collect();
    }
    tool.found_nothing = tool.kind == ToolKind::Search && text.starts_with("No matches");
    if text.starts_with("SUCCESS: File outline retrieved") {
        // The file was too long to show: these are none of its lines.
        tool.range = LineRange::Lines(0, 0);
    }
    if tool.outcome == Outcome::Failed {
        // What the command printed says more than the line Zed puts above it.
        let printed = text.split_once("\n\n").map(|(_, printed)| printed);
        let printed = printed.filter(|_| tool.kind == ToolKind::Shell);
        tool.error = Some(printed.unwrap_or(&text).to_owned());
    }
    tool
}

/// A string, or a list of strings and `{Text}` or `{type, text}` parts.
fn result_text(content: Option<&Value>) -> String {
    let part = |v: &Value| {
        let text = v.as_str().or_else(|| str_at(v, "Text"));
        text.or_else(|| str_at(v, "text")).map(str::to_owned)
    };
    match content {
        Some(Value::Array(parts)) => parts.iter().filter_map(part).collect::<Vec<_>>().join("\n"),
        Some(one) => part(one).unwrap_or_default(),
        None => String::new(),
    }
}

/// Zed says how a command ended only in the text for the model.
fn outcome(tool: &ToolCall, error: bool, text: &str) -> Outcome {
    let first = text.lines().next().unwrap_or_default();
    let refused = text.starts_with("The user stopped this command")
        || text.starts_with("Permission denied: user sent a follow-up message")
        || error
            && ["denied by user", "cancelled by user", "canceled by user"]
                .iter()
                .any(|s| first.contains(s));
    if refused {
        return Outcome::Rejected;
    }
    let command = tool.command.as_deref().unwrap_or_default();
    let ended = text.strip_prefix(&format!("Command \"{command}\" "));
    let failed = tool.kind == ToolKind::Shell
        && (text.starts_with("Command terminated unexpectedly")
            || ended.is_some_and(|e| {
                e.starts_with("failed with exit code") || e.starts_with("timed out")
            }));
    match error || failed {
        true => Outcome::Failed,
        false => Outcome::Ok,
    }
}

fn kind(name: &str) -> ToolKind {
    match name {
        "read_file" => ToolKind::Read,
        "grep" | "find_path" | "list_directory" | "find_references" | "go_to_definition" => {
            ToolKind::Search
        }
        "edit_file" | "write_file" | "delete_path" | "move_path" | "copy_path"
        | "rename_symbol" | "apply_code_action" => ToolKind::Edit,
        "terminal" | "sandboxed_terminal" => ToolKind::Shell,
        "spawn_agent" => ToolKind::Subagent,
        // Zed doesn't record which tools come from an MCP server.
        _ => ToolKind::Other,
    }
}
