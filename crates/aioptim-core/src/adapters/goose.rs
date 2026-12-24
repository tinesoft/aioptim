//! goose (`gse`): the SQLite database `sessions.db`, or the `*.jsonl` files of the versions before it.
//!
//! See `.scratch/aioptim/research/harness-store-goose.md`. The database has the tokens of each call
//! since its version 15, and before that one sum for the session.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, NaiveDateTime, Utc};
use rusqlite::{Connection, Row};
use serde_json::Value;

use super::common::{
    content_text, entries, first_line, open_db, parse_ts, records, str_at, u64_at, xdg_data,
    ParseErrors,
};
use super::{Adapter, AdapterWarning, ReadFile, StoreFile};
use crate::command;
use crate::model::{
    estimate_tokens, AddOn, AddOnKind, Call, Event, HarnessId, LineRange, Outcome, Replaced,
    Session, SessionKey, ToolCall, ToolKind, Usage,
};
use crate::Env;

pub(crate) struct Goose;

/// The folders that can hold its sessions: one for each kind of OS, or the one the user named.
fn roots(env: &Env) -> Vec<PathBuf> {
    let named = env.var("GOOSE_PATH_ROOT").map(PathBuf::from);
    if let Some(root) = named.filter(|r| r.is_absolute()) {
        return vec![root.join("data/sessions")];
    }
    let mut roots = vec![xdg_data(env).join("goose/sessions")];
    if let Some(windows) = env.var("APPDATA") {
        roots.push(Path::new(windows).join("Block/goose/data/sessions"));
    }
    roots
}

impl Adapter for Goose {
    fn harness(&self) -> HarnessId {
        HarnessId::Gse
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        roots(env)
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        let mut files = vec![];
        for root in roots(env) {
            let db = root.join("sessions.db");
            if db.is_file() {
                // The first run with a database copied the files into it.
                files.push(StoreFile::sqlite(db));
                continue;
            }
            let old = entries(&root).into_iter();
            let old = old.filter(|p| p.extension().is_some_and(|e| e == "jsonl"));
            files.extend(old.map(StoreFile::file));
        }
        files
    }

    fn read(&self, file: &StoreFile, from: &Path, only: Option<&HashSet<&str>>) -> ReadFile {
        if file.sqlite {
            read_db(&file.path, from, only)
        } else {
            read_jsonl(&file.path)
        }
    }
}

/// Whole seconds; some versions wrote milliseconds.
fn time(n: i64) -> Option<DateTime<Utc>> {
    if n > 100_000_000_000 {
        DateTime::from_timestamp_millis(n)
    } else {
        DateTime::from_timestamp(n, 0)
    }
}

/// `2026-12-10 12:00:00` as SQLite writes it, in UTC, or RFC 3339.
fn date(text: &str) -> Option<DateTime<Utc>> {
    parse_ts(text).or_else(|| {
        let plain = NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f");
        plain.ok().map(|t| t.and_utc())
    })
}

/// The tokens of a call, or of a session. goose counts the cached ones in the input.
fn usage(input: u64, output: u64, cache_read: u64, cache_write: u64) -> Option<Usage> {
    let usage = Usage {
        input: input.saturating_sub(cache_read + cache_write),
        output,
        cache_read,
        cache_write,
        cache_write_1h: 0,
    };
    (usage != Usage::default()).then_some(usage)
}

#[derive(Default)]
struct Head {
    id: String,
    name: Option<String>,
    parent: Option<String>,
    folder: Option<String>,
    created: Option<DateTime<Utc>>,
    updated: Option<DateTime<Utc>>,
    model: String,
    /// The tokens of the whole session.
    total: Option<Usage>,
}

/// What goose recorded about one call.
struct Entry {
    ts: Option<DateTime<Utc>>,
    model: Option<String>,
    usage: Option<Usage>,
    /// The sum of the calls from before goose recorded each.
    carried: bool,
    compaction: bool,
}

struct Message {
    ts: Option<DateTime<Utc>>,
    role: String,
    content: Value,
    /// Whether the user sees it: the summary of a compaction is only for the model.
    visible: bool,
}

fn read_db(path: &Path, from: &Path, only: Option<&HashSet<&str>>) -> ReadFile {
    let (tables, conn) = match open_db(from) {
        Ok(opened) => opened,
        Err(e) => return ReadFile::unreadable(path, e.to_string()),
    };
    let mut out = ReadFile::default();
    let mut unknown = |what: String| {
        out.warnings.push(AdapterWarning::UnknownFormat { what });
    };
    if !tables.contains("sessions") || !tables.contains("messages") {
        unknown("no session tables".to_owned());
        return out;
    }
    let mut errors = ParseErrors::default();
    match read_tables(&conn, tables.contains("usage_ledger"), only, &mut errors) {
        Ok(sessions) => out.sessions = sessions,
        Err(e) => unknown(format!("session tables: {e}")),
    }
    out.warnings.extend(errors.warning());
    out
}

fn columns(conn: &Connection, table: &str) -> rusqlite::Result<HashSet<String>> {
    conn.prepare("SELECT name FROM pragma_table_info(?1)")?
        .query_map([table], |r| r.get(0))?
        .collect()
}

fn read_tables(
    conn: &Connection,
    ledger: bool,
    only: Option<&HashSet<&str>>,
    errors: &mut ParseErrors,
) -> rusqlite::Result<Vec<Session>> {
    // Each version of goose adds columns.
    let known = columns(conn, "sessions")?;
    let or_null = |name: &str| match known.contains(name) {
        true => name.to_owned(),
        false => format!("NULL AS {name}"),
    };
    let wanted = [
        "id",
        "name",
        "description",
        "session_type",
        "parent_session_id",
        "working_dir",
        "created_at",
        "updated_at",
        "model_config_json",
        "accumulated_input_tokens",
        "accumulated_output_tokens",
        "accumulated_cache_read_tokens",
        "accumulated_cache_write_tokens",
    ];
    let mut heads = conn.prepare(&format!(
        "SELECT {} FROM sessions ORDER BY created_at, id",
        wanted.map(or_null).join(", ")
    ))?;
    let text = |r: &Row, name: &str| -> rusqlite::Result<Option<String>> {
        Ok(r.get::<_, Option<String>>(name)?.filter(|t| !t.is_empty()))
    };
    let count = |r: &Row, name: &str| -> rusqlite::Result<u64> {
        Ok(r.get::<_, Option<i64>>(name)?.unwrap_or(0).max(0) as u64)
    };
    let heads: Vec<Head> = heads
        .query_map([], |r| {
            // goose's own work, such as naming a session.
            if text(r, "session_type")?.as_deref() == Some("hidden") {
                return Ok(None);
            }
            let config: Value = text(r, "model_config_json")?
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            Ok(Some(Head {
                id: r.get("id")?,
                name: text(r, "name")?.or(text(r, "description")?),
                parent: text(r, "parent_session_id")?,
                folder: text(r, "working_dir")?,
                created: text(r, "created_at")?.as_deref().and_then(date),
                updated: text(r, "updated_at")?.as_deref().and_then(date),
                model: str_at(&config, "model_name").unwrap_or_default().to_owned(),
                total: usage(
                    count(r, "accumulated_input_tokens")?,
                    count(r, "accumulated_output_tokens")?,
                    count(r, "accumulated_cache_read_tokens")?,
                    count(r, "accumulated_cache_write_tokens")?,
                ),
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .filter(|h| only.is_none_or(|ids| ids.contains(h.id.as_str())))
        .collect();
    let mut messages = conn.prepare(&format!(
        "SELECT id, role, content_json, created_timestamp, {} FROM messages
         WHERE session_id = ?1 ORDER BY created_timestamp, id",
        match columns(conn, "messages")?.contains("metadata_json") {
            true => "metadata_json",
            false => "NULL AS metadata_json",
        }
    ))?;
    let mut calls = match ledger {
        true => Some(conn.prepare(
            "SELECT created_timestamp, model, input_tokens, output_tokens, cache_read_tokens,
                cache_write_tokens, cost_source, is_compaction
             FROM usage_ledger WHERE session_id = ?1 ORDER BY created_timestamp, id",
        )?),
        false => None,
    };
    let mut sessions = vec![];
    for head in heads {
        let mut said = vec![];
        let mut rows = messages.query([&head.id])?;
        while let Some(r) = rows.next()? {
            let content: String = r.get("content_json")?;
            let content = match serde_json::from_str(&content) {
                Ok(content) => content,
                Err(e) => {
                    let id: i64 = r.get("id")?;
                    errors.add(|| format!("message {id}: {e}"));
                    continue;
                }
            };
            let about: Value = text(r, "metadata_json")?
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            said.push(Message {
                ts: time(r.get("created_timestamp")?),
                role: r.get("role")?,
                content,
                visible: about.get("userVisible") != Some(&false.into()),
            });
        }
        let mut entries = VecDeque::new();
        if let Some(calls) = &mut calls {
            let mut rows = calls.query([&head.id])?;
            while let Some(r) = rows.next()? {
                entries.push_back(Entry {
                    ts: time(r.get("created_timestamp")?),
                    model: text(r, "model")?,
                    usage: usage(
                        count(r, "input_tokens")?,
                        count(r, "output_tokens")?,
                        count(r, "cache_read_tokens")?,
                        count(r, "cache_write_tokens")?,
                    ),
                    carried: text(r, "cost_source")?.as_deref() == Some("carried_forward"),
                    compaction: count(r, "is_compaction")? > 0,
                });
            }
        }
        sessions.extend(session(head, said, entries));
    }
    Ok(sessions)
}

/// The first line is about the session, and each other is a message.
fn read_jsonl(path: &Path) -> ReadFile {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => return ReadFile::unreadable(path, e.to_string()),
    };
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut head = Head {
        id: stem.into_owned(),
        ..Head::default()
    };
    let mut said = vec![];
    let warning = records(&text, |v| {
        if v.get("role").is_none() {
            let text = |key| str_at(v, key).filter(|t| !t.is_empty()).map(str::to_owned);
            head.name = text("description");
            head.folder = text("working_dir");
            // These versions didn't record the cache.
            head.total = usage(
                u64_at(v, "accumulated_input_tokens"),
                u64_at(v, "accumulated_output_tokens"),
                0,
                0,
            );
            return;
        }
        said.push(Message {
            ts: v.get("created").and_then(Value::as_i64).and_then(time),
            role: str_at(v, "role").unwrap_or_default().to_owned(),
            content: v.get("content").cloned().unwrap_or_default(),
            visible: v.pointer("/metadata/userVisible") != Some(&false.into()),
        });
    });
    ReadFile {
        sessions: session(head, said, VecDeque::new()).into_iter().collect(),
        warnings: warning.into_iter().collect(),
    }
}

fn session(head: Head, messages: Vec<Message>, ledger: VecDeque<Entry>) -> Option<Session> {
    let times = || messages.iter().filter_map(|m| m.ts);
    let started = head.created.or_else(|| times().min())?;
    let updated = head.updated.or_else(|| times().max()).unwrap_or(started);
    // Without a ledger the answers tell the calls apart, and there is one sum for all.
    let each = ledger.iter().any(|e| !e.carried);
    let total = head.total.filter(|_| ledger.is_empty());
    let mut t = Transcript {
        folder: head.folder.clone().unwrap_or_default().into(),
        model: head.model,
        ledger,
        events: vec![],
        first_prompt: None,
        subagent: head.parent.is_some(),
        used: vec![],
        last_text: None,
        open: HashMap::new(),
    };
    let mut answering = false;
    for message in &messages {
        t.calls(message.ts);
        let answer = message.role == "assistant";
        if answer && !answering && !each {
            t.events.push(Event::Call(Call {
                id: None,
                ts: message.ts,
                model: t.model.clone(),
                usage: None,
            }));
        }
        // One answer can be several messages.
        answering = answer;
        t.message(message);
    }
    t.calls(None);
    if let Some(usage) = total {
        t.events.push(Event::Total {
            model: t.model.clone(),
            usage,
        });
    }
    let key = |id: String| SessionKey {
        harness: HarnessId::Gse,
        id,
    };
    Some(Session {
        key: key(head.id),
        project: head.folder.map(PathBuf::from),
        title: head.name.or(t.first_prompt),
        started,
        updated: updated.max(started),
        parent: head.parent.map(key),
        subagent: None,
        returned_tokens: t.last_text.filter(|_| t.subagent),
        loaded: vec![],
        used: Some(t.used),
        events: t.events,
    })
}

struct Transcript {
    /// Where the relative paths of its tools start.
    folder: PathBuf,
    model: String,
    ledger: VecDeque<Entry>,
    events: Vec<Event>,
    first_prompt: Option<String>,
    subagent: bool,
    used: Vec<AddOn>,
    /// Size of the last text the model wrote.
    last_text: Option<u64>,
    /// Tools without a result yet.
    open: HashMap<String, ToolCall>,
}

impl Transcript {
    /// Adds the calls recorded up to `until`, or all of them.
    fn calls(&mut self, until: Option<DateTime<Utc>>) {
        while let Some(next) = self.ledger.front() {
            if matches!((next.ts, until), (Some(ts), Some(until)) if ts > until) {
                break;
            }
            let Some(entry) = self.ledger.pop_front() else {
                break;
            };
            let model = entry.model.unwrap_or_else(|| self.model.clone());
            match (entry.carried, entry.usage) {
                (true, Some(usage)) => self.events.push(Event::Total { model, usage }),
                (true, None) => {}
                (false, usage) => self.events.push(Event::Call(Call {
                    id: None,
                    ts: entry.ts,
                    model,
                    usage,
                })),
            }
            if entry.compaction {
                self.events.push(Event::Compaction { ts: entry.ts });
            }
        }
    }

    fn message(&mut self, message: &Message) {
        let blocks = message.content.as_array();
        let blocks = blocks.map(Vec::as_slice).unwrap_or_default();
        let mut answers = false;
        for block in blocks {
            let id = str_at(block, "id").unwrap_or_default();
            match str_at(block, "type") {
                Some("toolRequest") => {
                    if let Some(tool) = self.ask(block, message.ts) {
                        self.open.insert(id.to_owned(), tool);
                    }
                }
                Some("toolResponse") => {
                    answers = true;
                    // Only now: the tokens of the call that asked for it are recorded in between.
                    if let Some(mut tool) = self.open.remove(id) {
                        let result = block.get("toolResult").unwrap_or(&Value::Null);
                        finish(&mut tool, result, &self.folder);
                        self.events.push(Event::Tool(tool));
                    }
                }
                Some("text") if message.role == "assistant" => {
                    self.last_text = str_at(block, "text").map(estimate_tokens);
                }
                _ => {}
            }
        }
        if message.role == "user" && !answers && message.visible {
            let text = content_text(Some(&message.content));
            self.first_prompt = self.first_prompt.take().or_else(|| first_line(&text));
            self.events.push(Event::Prompt {
                ts: message.ts,
                text: (!self.subagent && !text.is_empty()).then_some(text),
            });
        }
    }

    fn ask(&mut self, block: &Value, ts: Option<DateTime<Utc>>) -> Option<ToolCall> {
        // A call goose could not read has an `error` in place of the value.
        let call = block.pointer("/toolCall/value")?;
        let name = str_at(call, "name").unwrap_or("tool");
        let input = call.get("arguments").unwrap_or(&Value::Null);
        if let Some((extension, _)) = name.split_once("__") {
            self.used.push(AddOn::new(AddOnKind::Mcp, extension));
        }
        let mut tool = ToolCall::new(name, kind(name, input));
        // When it was asked for. The time of its result includes the wait for the user to allow it,
        // so it isn't known how long it ran.
        tool.started = ts;
        if matches!(tool.kind, ToolKind::Read | ToolKind::Edit) {
            tool.file = str_at(input, "path").map(|p| self.folder.join(p));
        }
        match tool.kind {
            ToolKind::Edit => {
                let both = |old, new| Some((str_at(input, old)?, str_at(input, new)?));
                let both = both("before", "after").or_else(|| both("old_str", "new_str"));
                tool.replaced = both
                    .map(|(old, new)| Replaced::new(old, new))
                    .into_iter()
                    .collect();
            }
            ToolKind::Shell => tool.command = str_at(input, "command").map(str::to_owned),
            ToolKind::Read => {
                let lines = input.get("view_range").and_then(Value::as_array);
                if let Some([from, to]) = lines.map(Vec::as_slice) {
                    let from = from.as_u64().unwrap_or(1);
                    // -1 is the last line.
                    tool.range = LineRange::Lines(from, to.as_u64().unwrap_or(u64::MAX));
                }
            }
            _ => {}
        }
        Some(tool)
    }
}

/// goose names the tools of an extension `extension__tool`, and its own come from `developer`.
fn kind(name: &str, input: &Value) -> ToolKind {
    match name.strip_prefix("developer__").unwrap_or(name) {
        "shell" => ToolKind::Shell,
        "write" | "edit" => ToolKind::Edit,
        "tree" => ToolKind::Search,
        "text_editor" if str_at(input, "command") == Some("view") => ToolKind::Read,
        "text_editor" => ToolKind::Edit,
        "delegate" | "subagent" => ToolKind::Subagent,
        other if other.contains("__") => ToolKind::Mcp,
        _ => ToolKind::Other,
    }
}

fn finish(tool: &mut ToolCall, result: &Value, folder: &Path) {
    let value = result.get("value").unwrap_or(&Value::Null);
    // Older versions stored the content alone.
    let content = value.get("content").unwrap_or(value);
    let error = str_at(result, "error");
    let text = match error {
        Some(error) => error.to_owned(),
        None => content_text(Some(content)),
    };
    tool.output_tokens = estimate_tokens(&text);
    let shell = value.get("structuredContent").unwrap_or(&Value::Null);
    let code = shell.get("exit_code").and_then(Value::as_i64);
    tool.outcome = if text.starts_with("The user has declined to run this tool") {
        Outcome::Rejected
    } else if error.is_some()
        || value.get("isError") == Some(&true.into())
        || code.is_some_and(|c| c != 0)
        || shell.get("timed_out") == Some(&true.into())
    {
        Outcome::Failed
    } else if tool.kind == ToolKind::Shell && code.is_none() {
        // Before goose recorded the exit code, a failure looked like any other output.
        Outcome::Unknown
    } else {
        Outcome::Ok
    };
    if tool.outcome == Outcome::Failed {
        tool.error = Some(text.clone());
    }
    // goose has no tool to read a file, so models use commands.
    let shown = tool.command.as_deref().and_then(command::file_read);
    let cut = shell.get("output_truncated") == Some(&true.into())
        || text.contains("Full output saved to ")
        || text.contains("Captured portion saved to ");
    if let (Outcome::Ok, false, Some((file, range))) = (tool.outcome, cut, shown) {
        tool.kind = ToolKind::Read;
        tool.file = Some(folder.join(file));
        tool.range = range;
        if range == LineRange::Whole {
            let output = str_at(shell, "stdout").unwrap_or(&text);
            tool.total_lines = Some(output.lines().count() as u64);
        }
    }
}
