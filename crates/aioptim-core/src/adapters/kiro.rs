//! Kiro (`kir`): what its command line and its editor share in `~/.kiro/sessions/`, and the older
//! stores of the command line.
//!
//! See `.scratch/aioptim/research/harness-store-kiro.md`. Kiro counts credits, not tokens.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rusqlite::Connection;
use serde_json::Value;

use super::common::{entries, open_db, parse_ts, records, str_at, xdg_data, ParseErrors};
use super::events::Events;
use super::{Adapter, AdapterWarning, ReadFile, StoreFile};
use crate::model::{Call, HarnessId, LineRange, Outcome, Replaced, Session, ToolCall, ToolKind};
use crate::Env;

pub(crate) struct Kiro;

const MESSAGES: &str = "messages.jsonl";
const ABOUT: &str = "session.json";
const SUBAGENTS: &str = "sub-executions";
const CLASSIC: &str = "cli";

fn sessions_root(env: &Env) -> PathBuf {
    let root = env.var("KIRO_HOME").map(PathBuf::from);
    let root = root.unwrap_or_else(|| env.home().join(".kiro"));
    root.join("sessions")
}

/// Where the command line keeps its database, under the name it had before too.
fn databases(env: &Env) -> Vec<PathBuf> {
    let mut data = vec![
        xdg_data(env),
        env.home().join("Library/Application Support"),
    ];
    data.extend(
        ["LOCALAPPDATA", "APPDATA"]
            .iter()
            .filter_map(|var| env.var(var))
            .map(PathBuf::from),
    );
    let named = |data: PathBuf| ["kiro-cli", "amazon-q"].map(|name| data.join(name));
    data.into_iter()
        .flat_map(named)
        .map(|dir| dir.join("data.sqlite3"))
        .collect()
}

fn is_jsonl(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "jsonl")
}

impl Adapter for Kiro {
    fn harness(&self) -> HarnessId {
        HarnessId::Kir
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        let mut stores = vec![sessions_root(env)];
        let dirs = databases(env).into_iter();
        stores.extend(dirs.filter_map(|db| Some(db.parent()?.to_owned())));
        stores
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        let mut files = vec![];
        let root = sessions_root(env);
        // One folder for each project, and in it one for each session.
        for dir in entries(&root).iter().flat_map(|p| entries(p)) {
            let messages = dir.join(MESSAGES);
            if messages.is_file() {
                let about = vec![dir.join(ABOUT)];
                files.push(StoreFile::file(messages).with(about.clone()));
                let subagents = entries(&dir.join(SUBAGENTS)).into_iter();
                let subagents = subagents.filter(|p| is_jsonl(p));
                files.extend(subagents.map(|p| StoreFile::file(p).with(about.clone())));
            }
        }
        // Version 2 of the command line.
        let classic = entries(&root.join(CLASSIC)).into_iter();
        files.extend(classic.filter(|p| is_jsonl(p)).map(|p| {
            let about = p.with_extension("json");
            StoreFile::file(p).with(vec![about])
        }));
        let databases = databases(env).into_iter();
        files.extend(databases.filter(|p| p.is_file()).map(StoreFile::sqlite));
        files
    }

    fn read(&self, file: &StoreFile, from: &Path, only: Option<&HashSet<&str>>) -> ReadFile {
        if file.sqlite {
            read_db(&file.path, from, only)
        } else if !file.path.parent().is_some_and(|p| p.ends_with(CLASSIC)) {
            read_messages(&file.path)
        } else {
            read_classic(&file.path)
        }
    }
}

/// A time as text, or in milliseconds.
fn time(v: Option<&Value>) -> Option<DateTime<Utc>> {
    match v? {
        Value::String(s) => parse_ts(s),
        n => DateTime::from_timestamp_millis(n.as_i64()?),
    }
}

/// What a JSON file beside a session holds. A session can be read without it.
fn json(path: &Path) -> Value {
    let bytes = fs::read(path).unwrap_or_default();
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Reads the messages of a session, or of a subagent session in a folder inside its folder.
fn read_messages(path: &Path) -> ReadFile {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => return ReadFile::unreadable(path, e.to_string()),
    };
    let own = path.parent().unwrap_or(path);
    let subagent = own.ends_with(SUBAGENTS);
    let dir = own.parent().filter(|_| subagent).unwrap_or(own);
    let about = json(&dir.join(ABOUT));
    let name = |p: Option<&std::ffi::OsStr>| p.map(|n| n.to_string_lossy().into_owned());
    let whole = str_at(&about, "id").map(str::to_owned);
    let whole = whole.or_else(|| name(dir.file_name())).unwrap_or_default();
    let (id, parent) = match subagent {
        true => (name(path.file_stem()).unwrap_or_default(), Some(whole)),
        false => (whole, None),
    };
    let folder = about.pointer("/workspacePaths/0").and_then(Value::as_str);
    let model = str_at(&about, "modelId").unwrap_or_default();
    let mut reader = Reader::new(id, folder, model);
    let mut out = ReadFile::default();
    out.warnings
        .extend(records(&text, |record| reader.record(record)));
    let title = str_at(&about, "title").filter(|_| !subagent);
    out.sessions.extend(reader.finish(title, parent));
    out
}

/// Reads a session of version 2 of the command line.
fn read_classic(path: &Path) -> ReadFile {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => return ReadFile::unreadable(path, e.to_string()),
    };
    let about = json(&path.with_extension("json"));
    let id = str_at(&about, "session_id").map(str::to_owned);
    let id = id.or_else(|| Some(path.file_stem()?.to_string_lossy().into_owned()));
    let model = about.pointer("/session_state/rts_model_state/model_info/model_id");
    let model = model.and_then(Value::as_str).unwrap_or_default();
    let mut reader = Reader::new(id.unwrap_or_default(), str_at(&about, "cwd"), model);
    for key in ["created_at", "updated_at"] {
        reader.events.seen(time(about.get(key)));
    }
    let mut out = ReadFile::default();
    out.warnings
        .extend(records(&text, |record| reader.classic(record)));
    out.sessions
        .extend(reader.finish(str_at(&about, "title"), None));
    out
}

fn read_db(path: &Path, from: &Path, only: Option<&HashSet<&str>>) -> ReadFile {
    let (tables, conn) = match open_db(from) {
        Ok(opened) => opened,
        Err(e) => return ReadFile::unreadable(path, e.to_string()),
    };
    let mut out = ReadFile::default();
    let mut errors = ParseErrors::default();
    // Version 1 keeps one session for each folder, without its times.
    let wanted = [
        (
            "conversations_v2",
            "conversation_id, created_at, updated_at",
        ),
        ("conversations", "NULL, NULL, NULL"),
    ];
    let found: Vec<_> = wanted.iter().filter(|(t, _)| tables.contains(*t)).collect();
    let mut problem = found.is_empty().then(|| "no session tables".to_owned());
    for (table, columns) in found {
        match read_table(&conn, table, columns, path, only, &mut errors) {
            Ok(sessions) => out.sessions.extend(sessions),
            Err(e) => problem = Some(format!("table {table}: {e}")),
        }
    }
    let unknown = problem.map(|what| AdapterWarning::UnknownFormat { what });
    out.warnings
        .extend(unknown.into_iter().chain(errors.warning()));
    out
}

fn read_table(
    conn: &Connection,
    table: &str,
    columns: &str,
    path: &Path,
    only: Option<&HashSet<&str>>,
    errors: &mut ParseErrors,
) -> rusqlite::Result<Vec<Session>> {
    let mut rows = conn.prepare(&format!(
        "SELECT key, value, {columns} FROM {table} ORDER BY key"
    ))?;
    let mut rows = rows.query([])?;
    let mut sessions = vec![];
    while let Some(row) = rows.next()? {
        let (folder, value): (String, String) = (row.get(0)?, row.get(1)?);
        let value: Value = match serde_json::from_str(&value) {
            Ok(value) => value,
            Err(e) => {
                errors.add(|| e.to_string());
                continue;
            }
        };
        let id: Option<String> = row.get(2)?;
        let id = id.or_else(|| str_at(&value, "conversation_id").map(str::to_owned));
        let Some(id) = id.filter(|id| only.is_none_or(|ids| ids.contains(id.as_str()))) else {
            continue;
        };
        let mut reader = Reader::new(id, Some(&folder), "");
        for column in [3, 4] {
            let ms: Option<i64> = row.get(column)?;
            reader
                .events
                .seen(ms.and_then(DateTime::from_timestamp_millis));
        }
        let history = value.get("history").and_then(Value::as_array);
        for turn in history.into_iter().flatten() {
            reader.turn(turn);
        }
        if reader.events.last_ts.is_none() {
            let written = fs::metadata(path).and_then(|m| m.modified()).ok();
            reader.events.seen(written.map(DateTime::<Utc>::from));
        }
        sessions.extend(reader.finish(None, None));
    }
    Ok(sessions)
}

struct Reader {
    id: String,
    events: Events,
    calls: usize,
    cwd: Option<PathBuf>,
    model: String,
}

impl Reader {
    fn new(id: String, folder: Option<&str>, model: &str) -> Self {
        Reader {
            id,
            events: Events::default(),
            calls: 0,
            cwd: folder.map(PathBuf::from),
            model: model.to_owned(),
        }
    }

    fn finish(self, title: Option<&str>, parent: Option<String>) -> Option<Session> {
        let title = title.filter(|t| !t.is_empty()).map(str::to_owned);
        self.events
            .session(HarnessId::Kir, self.id, self.cwd, title, parent)
    }

    /// Goes on with the call being recorded, or starts another.
    fn call(&mut self, ts: Option<DateTime<Utc>>) {
        if self.events.open_call().is_none() {
            self.calls += 1;
            self.events.call(Call {
                // An update can leave a session in its old store too.
                id: Some(format!("kir {} {}", self.id, self.calls)),
                ts,
                model: self.model.clone(),
                usage: None,
            });
        }
    }

    fn ask(&mut self, id: Option<&str>, name: &str, args: &Value, ts: Option<DateTime<Utc>>) {
        self.call(ts);
        let mut tool = tool(name, args, self.cwd.as_deref());
        // When it was asked for. The time of its result can include the wait for the user to allow
        // it, so it isn't known how long it ran.
        tool.started = ts;
        self.events.ask(id, tool);
    }

    /// The result of a tool: the text the model saw.
    fn answer(&mut self, id: Option<&str>, text: &str, ok: bool) {
        let tool = id.and_then(|id| self.events.tool(id));
        let Some(tool) = tool else { return };
        let refused = [
            "Tool use was cancelled",
            "Tool use was denied",
            "Tool use was rejected",
        ];
        let outcome = match ok {
            _ if refused.iter().any(|r| text.starts_with(r)) => Outcome::Rejected,
            true => Outcome::Ok,
            false => Outcome::Failed,
        };
        tool.answered(text, outcome, None);
        // What a search in one file gives when nothing matches.
        tool.found_nothing |= ok && tool.kind == ToolKind::Search && text == "[]";
    }

    /// One result in the stores before version 3: blocks of text or JSON.
    fn blocks(&mut self, id: Option<&str>, blocks: Option<&Value>, ok: bool) {
        let (mut text, mut ok) = (String::new(), ok);
        for block in blocks.and_then(Value::as_array).into_iter().flatten() {
            // `{"kind": "text", "data": …}` in files, `{"Text": …}` in the database.
            let data = ["data", "Text", "Json"].iter().find_map(|k| block.get(k));
            let Some(data) = data else { continue };
            if let Some(status) = str_at(data, "exit_status") {
                // `0`, or `exit status: 0`.
                ok &= status.rsplit(' ').next() == Some("0");
                text.push_str(str_at(data, "stdout").unwrap_or_default());
                text.push_str(str_at(data, "stderr").unwrap_or_default());
            } else {
                match data {
                    Value::String(s) => text.push_str(s),
                    other => text.push_str(&other.to_string()),
                }
            }
        }
        self.answer(id, &text, ok);
    }

    /// One line of a session of version 2.
    fn classic(&mut self, record: &Value) {
        let data = record.get("data").unwrap_or(&Value::Null);
        let blocks = data.get("content").and_then(Value::as_array);
        let blocks = blocks.map(Vec::as_slice).unwrap_or_default();
        let ts = data.pointer("/meta/timestamp").and_then(Value::as_i64);
        let ts = ts.and_then(|s| DateTime::from_timestamp(s, 0));
        self.events.seen(ts);
        match str_at(record, "kind").unwrap_or_default() {
            "Prompt" => {
                let texts = blocks.iter().filter(|b| str_at(b, "kind") == Some("text"));
                let texts: Vec<&str> = texts.filter_map(|b| str_at(b, "data")).collect();
                self.events.prompt(&texts.join("\n"), ts);
            }
            "AssistantMessage" => {
                self.call(ts);
                for block in blocks {
                    if let (Some("toolUse"), Some(ask)) = (str_at(block, "kind"), block.get("data"))
                    {
                        let name = str_at(ask, "name").unwrap_or("tool");
                        let input = ask.get("input").unwrap_or(&Value::Null);
                        self.ask(str_at(ask, "toolUseId"), name, input, ts);
                    }
                }
            }
            "ToolResults" => {
                for result in blocks.iter().filter_map(|b| b.get("data")) {
                    let ok = str_at(result, "status") != Some("error");
                    self.blocks(str_at(result, "toolUseId"), result.get("content"), ok);
                }
            }
            // The user emptied the context: what was in it has to be read again.
            "Clear" => self.events.compaction(ts),
            _ => {}
        }
    }

    /// One turn in the database: what the user or the tools said, and the response.
    fn turn(&mut self, turn: &Value) {
        let null = Value::Null;
        let asked = turn.pointer("/user/timestamp").and_then(Value::as_str);
        let asked = asked.and_then(parse_ts);
        self.events.seen(asked);
        let content = turn.pointer("/user/content").unwrap_or(&null);
        for kind in ["ToolUseResults", "CancelledToolUses"] {
            let results = content.get(kind).and_then(|c| c.get("tool_use_results"));
            let results = results.and_then(Value::as_array);
            for result in results.into_iter().flatten() {
                let ok = str_at(result, "status") != Some("Error");
                self.blocks(str_at(result, "tool_use_id"), result.get("content"), ok);
            }
        }
        for kind in ["Prompt", "CancelledToolUses"] {
            let prompt = content.get(kind).and_then(|c| str_at(c, "prompt"));
            self.events.prompt(prompt.unwrap_or_default(), asked);
        }
        let about = turn.get("request_metadata").unwrap_or(&null);
        let ts = time(about.get("stream_end_timestamp_ms")).or(asked);
        self.events.seen(ts);
        if let Some(model) = str_at(about, "model_id") {
            self.model = model.to_owned();
        }
        self.call(ts);
        let uses = turn.pointer("/assistant/ToolUse/tool_uses");
        for ask in uses.and_then(Value::as_array).into_iter().flatten() {
            let name = str_at(ask, "name").unwrap_or("tool");
            let args = ask.get("args").unwrap_or(&null);
            self.ask(str_at(ask, "id"), name, args, ts);
        }
    }

    /// One line of `messages.jsonl`.
    fn record(&mut self, record: &Value) {
        let ts = time(record.get("timestamp"));
        self.events.seen(ts);
        let payload = record.get("payload").unwrap_or(&Value::Null);
        match str_at(payload, "type").unwrap_or_default() {
            "user" => {
                let text = str_at(payload, "content").unwrap_or_default();
                self.events.prompt(text, ts);
            }
            "assistant" => self.call(ts),
            "tool_call" => {
                let name = str_at(payload, "toolName").unwrap_or("tool");
                let args = payload.get("args").unwrap_or(&Value::Null);
                self.ask(str_at(payload, "toolCallId"), name, args, ts);
            }
            "tool_result" => {
                let text = str_at(payload, "content").unwrap_or_default();
                let ok = payload.get("success").and_then(Value::as_bool) != Some(false);
                self.answer(str_at(payload, "toolCallId"), text, ok);
            }
            "sub_agent_start" => {
                self.ask(str_at(payload, "subSessionId"), "subagent", payload, ts);
            }
            "sub_agent_complete" => {
                let ok = str_at(payload, "status") != Some("error");
                let key = if ok { "response" } else { "errorMessage" };
                let text = str_at(payload, key).unwrap_or_default();
                self.answer(str_at(payload, "subSessionId"), text, ok);
            }
            _ => {}
        }
    }
}

/// Every version names its tools in its own way: `fs_read`, `readFile`, `read`.
fn kind(name: &str) -> ToolKind {
    if name.starts_with("mcp_") || name.contains("___") {
        return ToolKind::Mcp;
    }
    let plain = name.replace(['_', '-'], "").to_lowercase();
    match plain.as_str() {
        "read" | "fsread" | "readfile" | "readfiles" | "readmultiplefiles" | "readcode" => {
            ToolKind::Read
        }
        "write" | "fswrite" | "fsappend" | "strreplace" | "createfile" | "editfile"
        | "deletefile" => ToolKind::Edit,
        "shell" | "executebash" | "executecmd" | "executepwsh" | "runcommand" => ToolKind::Shell,
        "grep" | "glob" | "ls" | "grepsearch" | "filesearch" | "listdirectory" => ToolKind::Search,
        "subagent" | "invokesubagent" | "usesubagent" | "delegate" => ToolKind::Subagent,
        _ => ToolKind::Other,
    }
}

fn tool(name: &str, args: &Value, cwd: Option<&Path>) -> ToolCall {
    let mut tool = ToolCall::new(name, kind(name));
    // Before version 3, a read is a list of what to read. Which part of the result is whose isn't
    // known when it has more than one.
    let several = args.get("operations").or(args.get("ops"));
    let args = match several.and_then(Value::as_array).map(Vec::as_slice) {
        Some([one]) => one,
        Some(_) => &Value::Null,
        None => args,
    };
    if matches!(str_at(args, "mode"), Some("Search" | "Directory")) {
        tool.kind = ToolKind::Search;
    }
    match tool.kind {
        ToolKind::Shell => tool.command = str_at(args, "command").map(str::to_owned),
        ToolKind::Read => match range(args) {
            Some(range) => {
                tool.about(str_at(args, "path"), cwd);
                tool.range = range;
            }
            None => tool.file = None,
        },
        ToolKind::Edit => {
            tool.about(str_at(args, "path"), cwd);
            tool.replaces(args);
            if let Some((old, new)) = str_at(args, "oldStr").zip(str_at(args, "newStr")) {
                tool.replaced.push(Replaced::new(old, new));
            }
        }
        _ => {}
    }
    tool
}

/// The lines a read asks for: none when they are counted from the end of the file.
fn range(args: &Value) -> Option<LineRange> {
    let number = |key: &str| args.get(key).and_then(Value::as_i64);
    let (offset, limit) = (number("offset"), number("limit"));
    if offset.is_some() || limit.is_some() {
        // The lines to skip, and how many to read.
        let from = u64::try_from(offset.unwrap_or(0)).ok()?;
        let count = limit.map_or(Some(u64::MAX), |n| u64::try_from(n).ok())?;
        return Some(LineRange::Lines(
            from.saturating_add(1),
            from.saturating_add(count),
        ));
    }
    let from = u64::try_from(number("start_line").unwrap_or(1))
        .ok()?
        .max(1);
    match number("end_line").unwrap_or(-1) {
        -1 if from == 1 => Some(LineRange::Whole),
        -1 => Some(LineRange::Lines(from, u64::MAX)),
        to => Some(LineRange::Lines(from, u64::try_from(to).ok()?)),
    }
}
