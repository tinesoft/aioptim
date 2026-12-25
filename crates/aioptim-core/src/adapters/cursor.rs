//! Cursor (`cur`), the Grok Build desktop app since 2026-11-30. It has three stores: the editor's
//! database `state.vscdb`, a `store.db` for each chat of its CLI, and a `session.sqlite` for each
//! chat of the app since its new name.
//!
//! See `.scratch/aioptim/research/harness-store-cursor.md`. Cursor is closed source: the shapes
//! below come from other tools that read these stores. The transcripts in `~/.cursor/projects`
//! repeat the same chats without any result, so they are never read.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chrono::{DateTime, FixedOffset, NaiveDateTime, TimeDelta, Utc};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

use super::common::{
    content_text, editor_users, entries, first_line, millis_at, open_db, parse_ts, str_at, u64_at,
    workspace_folder, ParseErrors,
};
use super::snapshot::Snapshot;
use super::{Adapter, AdapterWarning, ReadFile, StoreFile};
use crate::model::{
    estimate_tokens, Call, Event, HarnessId, LineRange, Outcome, Replaced, Session, SessionKey,
    ToolCall, ToolKind, Usage,
};
use crate::Env;

pub(crate) struct Cursor;

const EDITOR: &str = "state.vscdb";
const CLI: &str = "store.db";
const APP: &str = "session.sqlite";

fn editor_databases(env: &Env) -> Vec<PathBuf> {
    editor_users(env, &["Cursor"])
        .into_iter()
        .map(|user| user.join("globalStorage").join(EDITOR))
        .collect()
}

fn cli_root(env: &Env) -> PathBuf {
    env.var("CURSOR_DATA_DIR")
        .map_or_else(|| env.home().join(".cursor"), PathBuf::from)
}

/// Where the app keeps its chats: in its folder, or the two names that had before. A second backend
/// or host has a folder inside.
fn app_roots(env: &Env) -> Vec<PathBuf> {
    let names = [".grok/agent-host-daemon", ".cursor-agents", ".molten-glass"];
    let mut roots = vec![];
    for root in names.map(|name| env.home().join(name)) {
        roots.push(root.join("sessions"));
        for group in ["backends", "hosts"] {
            let inside = entries(&root.join(group)).into_iter();
            roots.extend(inside.map(|one| one.join("sessions")));
        }
    }
    roots
}

fn key(id: impl Into<String>) -> SessionKey {
    SessionKey {
        harness: HarnessId::Cur,
        id: id.into(),
    }
}

impl Adapter for Cursor {
    fn harness(&self) -> HarnessId {
        HarnessId::Cur
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        let mut stores = editor_databases(env);
        stores.extend(["chats", "acp-sessions"].map(|name| cli_root(env).join(name)));
        stores.extend(app_roots(env));
        stores
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        let cli = cli_root(env);
        let folders = entries(&cli.join("chats")).into_iter();
        let mut files = editor_databases(env);
        files.extend(
            folders
                .chain([cli.join("acp-sessions")])
                .flat_map(|folder| entries(&folder))
                .map(|chat| chat.join(CLI)),
        );
        files.extend(
            app_roots(env)
                .iter()
                .flat_map(|root| entries(root))
                .map(|chat| chat.join(APP)),
        );
        files.retain(|f| f.is_file());
        files.into_iter().map(StoreFile::sqlite).collect()
    }

    fn read(&self, file: &StoreFile, from: &Path, only: Option<&HashSet<&str>>) -> ReadFile {
        let (tables, conn) = match open_db(from) {
            Ok(opened) => opened,
            Err(e) => return ReadFile::unreadable(&file.path, e.to_string()),
        };
        let mut errors = ParseErrors::default();
        let mut out = ReadFile::default();
        let editor = file.path.ends_with(EDITOR);
        let table = match file.path.ends_with(CLI) {
            true => "blobs",
            false => "cursorDiskKV",
        };
        let sessions = if !tables.contains(table) {
            Ok(None)
        } else if editor {
            composers(&conn, &tables, &file.path, only, &mut errors).map(Some)
        } else {
            chat(&conn, &tables, &file.path, from, &mut errors).map(|s| Some(Vec::from_iter(s)))
        };
        let unknown = |what: String| AdapterWarning::UnknownFormat { what };
        match sessions {
            Ok(Some(sessions)) => out.sessions = sessions,
            // Cursor makes its table with the first chat.
            Ok(None) if editor => {}
            Ok(None) => out.warnings.push(unknown(format!("no {table} table"))),
            Err(e) => out.warnings.push(unknown(format!("{table} table: {e}"))),
        }
        out.warnings.extend(errors.warning());
        out
    }
}

// The editor's database: `cursorDiskKV` holds a `composerData:<chat>` for each chat, and a
// `bubbleId:<chat>:<bubble>` for each prompt, text, thought or tool in it.

fn composers(
    conn: &Connection,
    tables: &HashSet<String>,
    path: &Path,
    only: Option<&HashSet<&str>>,
    errors: &mut ParseErrors,
) -> rusqlite::Result<Vec<Session>> {
    let user = path.parent().and_then(Path::parent);
    let workspaces = user.map(|u| u.join("workspaceStorage")).unwrap_or_default();
    let mut windows: HashMap<String, String> = HashMap::new();
    if tables.contains("composerHeaders") {
        let mut heads = conn.prepare(
            "SELECT composerId, workspaceId FROM composerHeaders WHERE workspaceId IS NOT NULL",
        )?;
        let rows = heads.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        windows = rows.collect::<rusqlite::Result<_>>()?;
    }
    let mut chats = conn.prepare(
        "SELECT substr(key, 14), value FROM cursorDiskKV
         WHERE key >= 'composerData:' AND key < 'composerData;' AND value IS NOT NULL ORDER BY key",
    )?;
    let mut sessions = vec![];
    let mut rows = chats.query([])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        if only.is_some_and(|ids| !ids.contains(id.as_str())) {
            continue;
        }
        let about: Value = match serde_json::from_slice(row.get_ref(1)?.as_bytes()?) {
            Ok(about) => about,
            Err(e) => {
                errors.add(|| format!("{id}: {e}"));
                continue;
            }
        };
        let bubbles = bubbles(conn, &id, &about, errors)?;
        let window = about.pointer("/workspaceIdentifier/id");
        let window = window.and_then(Value::as_str);
        let window = window.or_else(|| windows.get(&id).map(String::as_str));
        let project = [
            "/workspaceIdentifier/uri/fsPath",
            "/trackedGitRepos/0/repoPath",
        ]
        .iter()
        .find_map(|at| about.pointer(at)?.as_str())
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| workspace_folder(&workspaces.join(window?)));
        sessions.extend(composer(id, &about, &bubbles, project));
    }
    Ok(sessions)
}

/// The bubbles of a chat in order. Their list is in the chat, or since 3.26 in rows of its own.
fn bubbles(
    conn: &Connection,
    id: &str,
    about: &Value,
    errors: &mut ParseErrors,
) -> rusqlite::Result<Vec<Value>> {
    let listed = about.get("fullConversationHeadersOnly");
    let mut list = listed
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if list.is_empty() {
        let mut chunks = conn.prepare_cached(
            "SELECT value FROM cursorDiskKV WHERE key >= ?1 AND key < ?2 ORDER BY key",
        )?;
        let from = format!("composerConvHeaders:{id}");
        let mut rows = chunks.query([format!("{from}:"), format!("{from};")])?;
        while let Some(row) = rows.next()? {
            match serde_json::from_slice::<Vec<Value>>(row.get_ref(0)?.as_bytes()?) {
                Ok(chunk) => list.extend(chunk),
                Err(e) => errors.add(|| format!("{id}: {e}")),
            }
        }
    }
    let mut one = conn.prepare_cached("SELECT value FROM cursorDiskKV WHERE key = ?1")?;
    let mut out = vec![];
    for head in &list {
        let Some(bubble) = str_at(head, "bubbleId") else {
            continue;
        };
        let value: Option<Option<Vec<u8>>> = one
            .query_row([format!("bubbleId:{id}:{bubble}")], |r| {
                let value = r.get_ref(0)?.as_bytes_or_null()?;
                Ok(value.map(<[u8]>::to_vec))
            })
            .optional()?;
        match value.flatten().map(|v| serde_json::from_slice(&v)) {
            Some(Ok(value)) => out.push(value),
            Some(Err(e)) => errors.add(|| format!("{id}: {e}")),
            None => {}
        }
    }
    Ok(out)
}

fn composer(
    id: String,
    about: &Value,
    bubbles: &[Value],
    project: Option<PathBuf>,
) -> Option<Session> {
    let times = || bubbles.iter().filter_map(created);
    let started = millis_at(about, "createdAt").or_else(|| times().min())?;
    let updated = millis_at(about, "lastUpdatedAt").max(times().max());
    let subagent = about.get("subagentInfo").unwrap_or(&Value::Null);
    let parent = str_at(subagent, "parentComposerId").filter(|p| *p != id);
    let mut t = Bubbles {
        folder: project.clone().unwrap_or_default(),
        model: model(about.pointer("/modelConfig/modelName")),
        // Newer versions give a prompt the model it was sent to, except those Cursor wrote.
        marked: bubbles.iter().any(|b| kind_of(b) == 1 && has_model(b)),
        subagent: parent.is_some(),
        ..Bubbles::default()
    };
    for bubble in bubbles {
        t.bubble(bubble);
    }
    Some(Session {
        key: key(id),
        project,
        title: str_at(about, "name")
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .or(t.first_prompt),
        started,
        updated: updated.map_or(started, |u| u.max(started)),
        parent: parent.map(key),
        subagent: str_at(subagent, "subagentTypeName").map(str::to_owned),
        returned_tokens: t.last_text.filter(|_| t.subagent),
        loaded: vec![],
        // Which skills were used isn't recorded.
        used: None,
        events: t.events,
    })
}

fn created(bubble: &Value) -> Option<DateTime<Utc>> {
    let text = str_at(bubble, "createdAt").and_then(parse_ts);
    text.or_else(|| millis_at(bubble, "createdAt"))
        .or_else(|| millis_at(bubble, "startedAtMs"))
}

/// 1 for a prompt, 2 for what the model wrote.
fn kind_of(bubble: &Value) -> u64 {
    u64_at(bubble, "type")
}

fn has_model(bubble: &Value) -> bool {
    bubble.pointer("/modelInfo/modelName").is_some()
}

/// `default` stands for whichever model Cursor chose, which it doesn't record.
fn model(name: Option<&Value>) -> String {
    let name = name.and_then(Value::as_str);
    name.filter(|n| *n != "default")
        .unwrap_or_default()
        .to_owned()
}

#[derive(Default)]
struct Bubbles {
    folder: PathBuf,
    model: String,
    marked: bool,
    subagent: bool,
    events: Vec<Event>,
    first_prompt: Option<String>,
    last_text: Option<u64>,
    /// The place in `events` of the call the next bubble can belong to.
    call: Option<usize>,
    /// That call has run a tool.
    ran: bool,
}

impl Bubbles {
    fn bubble(&mut self, bubble: &Value) {
        let ts = created(bubble);
        let text = str_at(bubble, "text").unwrap_or_default();
        if has_model(bubble) {
            let named = model(bubble.pointer("/modelInfo/modelName"));
            if !named.is_empty() {
                self.model = named;
            }
        }
        if kind_of(bubble) == 1 {
            let typed = !self.subagent && (has_model(bubble) || !self.marked);
            let text = Some(text).filter(|t| typed && !t.trim().is_empty());
            let first = text.and_then(first_line);
            self.first_prompt = self.first_prompt.take().or(first);
            self.call = None;
            self.events.push(Event::Prompt {
                ts,
                text: text.map(str::to_owned),
            });
            return;
        }
        let tool = bubble.get("toolFormerData");
        let tool = tool.filter(|t| str_at(t, "name").is_some_and(|n| !n.is_empty()));
        let count = bubble.get("tokenCount").unwrap_or(&Value::Null);
        let usage = Usage {
            input: u64_at(count, "inputTokens"),
            output: u64_at(count, "outputTokens"),
            ..Usage::default()
        };
        // Newer versions write zeros.
        let usage = (usage != Usage::default()).then_some(usage);
        let thought = bubble.get("thinking").is_some_and(|t| !t.is_null());
        if tool.is_none() && usage.is_none() && !thought && text.is_empty() {
            return;
        }
        self.answer(bubble, ts, usage, tool.is_some());
        if !text.is_empty() {
            self.last_text = Some(estimate_tokens(text));
        }
        if let Some(tool) = tool {
            self.ran = true;
            let tool = editor_tool(bubble, tool, ts, &self.folder);
            self.events.push(Event::Tool(tool));
        }
    }

    /// Adds a call, unless the bubble goes on with the last one. Cursor doesn't say which bubbles
    /// one response gave: tools with nothing between them count as asked for together.
    fn answer(
        &mut self,
        bubble: &Value,
        ts: Option<DateTime<Utc>>,
        usage: Option<Usage>,
        tool: bool,
    ) {
        let ran = self.ran;
        let id = str_at(bubble, "bubbleId").map(|id| format!("cur {id}"));
        let last = self.call.and_then(|at| self.events.get_mut(at));
        if let Some(Event::Call(call)) = last {
            let goes_on = match usage {
                Some(_) => call.usage.is_none() && !ran,
                None => tool || !ran,
            };
            if goes_on {
                call.usage = call.usage.or(usage);
                return;
            }
        }
        self.call = Some(self.events.len());
        self.ran = false;
        self.events.push(Event::Call(Call {
            id,
            ts,
            model: self.model.clone(),
            usage,
        }));
    }
}

/// JSON in a string, as Cursor keeps what goes in and out of a tool.
fn inner(v: &Value, key: &str) -> Value {
    let text = str_at(v, key).unwrap_or_default();
    serde_json::from_str(text).unwrap_or_default()
}

fn editor_tool(bubble: &Value, data: &Value, ts: Option<DateTime<Utc>>, folder: &Path) -> ToolCall {
    let (params, raw) = (inner(data, "params"), inner(data, "rawArgs"));
    let more = data.get("additionalData").unwrap_or(&Value::Null);
    let result = inner(data, "result");
    let mut tool = ToolCall::new(str_at(data, "name").unwrap_or("tool"), ToolKind::Other);
    tool.kind = match u64_at(data, "tool") {
        // MCP tools have a name of their own.
        19 | 49 => ToolKind::Mcp,
        _ => kind(&tool.name),
    };
    ask(&mut tool, &[&params, &raw], folder);
    tool.background = params.get("isBackground") == Some(&true.into());

    let ran = millis_at(more, "startedAtMs");
    tool.started = ran.or_else(|| millis_at(bubble, "startedAtMs")).or(ts);
    // Without the time a command ran, its end can include the wait for the user to allow it.
    if ran.is_some() || tool.kind != ToolKind::Shell {
        tool.ended = millis_at(bubble, "completedAtMs");
    }

    let text = ["contents", "output"]
        .iter()
        .find_map(|k| str_at(&result, k))
        .or_else(|| str_at(data, "result"))
        .unwrap_or_default();
    tool.output_tokens = estimate_tokens(text);
    let exit = result.get("exitCode").and_then(Value::as_i64);
    let status = str_at(data, "status").unwrap_or_default();
    let state = str_at(more, "status").unwrap_or_default();
    tool.outcome = if status == "cancelled"
        || state == "rejected"
        || str_at(data, "userDecision") == Some("rejected")
        || result.get("rejected") == Some(&true.into())
    {
        Outcome::Rejected
    } else if status == "error" || state == "error" || exit.is_some_and(|e| e != 0) {
        Outcome::Failed
    } else if status == "completed" {
        Outcome::Ok
    } else {
        Outcome::Unknown
    };
    if tool.outcome == Outcome::Failed {
        let error = inner(data, "error");
        let error = ["modelVisibleErrorMessage", "clientVisibleErrorMessage"]
            .iter()
            .find_map(|k| str_at(&error, k))
            .or_else(|| str_at(data, "error"));
        let printed = Some(text).filter(|t| !t.is_empty());
        tool.error = printed.or(error).map(str::to_owned);
    }
    match tool.kind {
        ToolKind::Read => {
            let lines = result.get("totalLinesInFile").and_then(Value::as_u64);
            tool.total_lines = lines.filter(|n| *n > 0);
        }
        ToolKind::Edit => {
            // The names of the whole file before and after, made from its text.
            let names = str_at(&result, "beforeContentId").zip(str_at(&result, "afterContentId"));
            tool.replaced = names
                .map(|(a, b)| Replaced::new(a, b))
                .into_iter()
                .collect();
        }
        ToolKind::Search => {
            // A search only keeps how much it found; one by name keeps the files.
            let files = |v: &Value| v.get("totalFiles").and_then(Value::as_u64);
            let folders = result.get("directories").and_then(Value::as_array);
            let found = files(more).or_else(|| Some(folders?.iter().filter_map(files).sum()));
            tool.found_nothing = tool.outcome == Outcome::Ok && found == Some(0);
        }
        _ => {}
    }
    tool
}

/// What the tool was asked for, from the first of `inputs` that says it.
fn ask(tool: &mut ToolCall, inputs: &[&Value], folder: &Path) {
    let text = |names: &[&str]| {
        let all = inputs
            .iter()
            .flat_map(|v| names.iter().map(|n| str_at(v, n)));
        all.flatten().find(|t| !t.is_empty())
    };
    let number = |names: &[&str]| {
        let all = inputs.iter().flat_map(|v| names.iter().map(|n| v.get(*n)));
        all.flatten().find_map(Value::as_i64)
    };
    match tool.kind {
        ToolKind::Shell => tool.command = text(&["command"]).map(str::to_owned),
        ToolKind::Read | ToolKind::Edit => {
            let names = [
                "targetFile",
                "relativeWorkspacePath",
                "path",
                "target_file",
                "file_path",
                "target_notebook",
            ];
            tool.file = text(&names).map(|p| folder.join(p));
        }
        _ => {}
    }
    if tool.kind == ToolKind::Read {
        let whole = ["shouldReadEntireFile", "should_read_entire_file"];
        let whole = inputs
            .iter()
            .any(|v| whole.iter().any(|k| v.get(*k) == Some(&true.into())));
        let from = number(&["offset", "startLineOneIndexed", "start_line_one_indexed"]);
        let last = number(&[
            "endLineOneIndexedInclusive",
            "end_line_one_indexed_inclusive",
        ]);
        let last = last.or_else(|| Some(from.unwrap_or(1).max(1) + number(&["limit"])? - 1));
        tool.range = match (from, last) {
            _ if whole => LineRange::Whole,
            (None | Some(0 | 1), None) => LineRange::Whole,
            // Counted from the end: which lines these are isn't known here.
            (Some(..0), _) => LineRange::Lines(0, 0),
            (from, last) => LineRange::Lines(
                from.unwrap_or(1).max(1) as u64,
                last.map_or(u64::MAX, |n| n.max(0) as u64),
            ),
        };
    }
}

/// Both the names of the editor's records and those the model uses.
fn kind(name: &str) -> ToolKind {
    match name {
        "read_file" | "read_file_v2" | "Read" => ToolKind::Read,
        "list_dir"
        | "list_dir_v2"
        | "grep"
        | "grep_search"
        | "ripgrep"
        | "ripgrep_search"
        | "ripgrep_raw_search"
        | "file_search"
        | "glob_file_search"
        | "codebase_search"
        | "semantic_search"
        | "semantic_search_full"
        | "search_symbols"
        | "Glob"
        | "Grep"
        | "LS"
        | "SemanticSearch" => ToolKind::Search,
        "edit_file" | "edit_file_v2" | "search_replace" | "write" | "MultiEdit" | "reapply"
        | "edit_notebook" | "delete_file" | "apply_patch" | "StrReplace" | "MultiStrReplace"
        | "Write" | "EditNotebook" | "Delete" | "ApplyPatch" => ToolKind::Edit,
        "run_terminal_cmd" | "run_terminal_command" | "run_terminal_command_v2" | "Shell" => {
            ToolKind::Shell
        }
        "task" | "task_v2" | "Task" => ToolKind::Subagent,
        _ if name.starts_with("mcp") => ToolKind::Mcp,
        _ => ToolKind::Other,
    }
}

// The CLI and the app keep one database for each chat, with the messages as the model got them.

fn chat(
    conn: &Connection,
    tables: &HashSet<String>,
    path: &Path,
    copy: &Path,
    errors: &mut ParseErrors,
) -> rusqlite::Result<Option<Session>> {
    let Some(folder) = path.parent() else {
        return Ok(None);
    };
    let id = folder.file_name().unwrap_or_default().to_string_lossy();
    let file = std::fs::read(folder.join("meta.json")).unwrap_or_default();
    let about = serde_json::from_slice(&file).ok();
    let mut about = about.filter(Value::is_object).unwrap_or_else(|| json!({}));
    let cli = path.ends_with(CLI);
    let mut t = Messages::default();
    let mut parent = None;
    if cli {
        let head = if tables.contains("meta") {
            cli_head(conn)?
        } else {
            Value::Null
        };
        t.model = model(head.get("lastUsedModel"));
        for (from, to) in [("name", "title"), ("createdAt", "createdAtMs")] {
            if about.get(to).is_none() {
                about[to] = head[from].clone();
            }
        }
        t.subagent = about.get("isSubagent") == Some(&true.into());
    } else {
        parent = app_parent(folder, copy, &id);
        t.subagent = parent.is_some();
        if tables.contains("ItemTable") {
            // An older chat was copied here from the editor's database, which still has it.
            t.copied = item(conn, "agentHost:legacyMigration")?
                .and_then(|copied| millis_at(&copied, "migratedAtMs"));
        }
    }
    let project = str_at(&about, "cwd").or_else(|| about.pointer("/workspacePaths/0")?.as_str());
    let project = project.filter(|p| !p.is_empty()).map(PathBuf::from);
    let started = millis_at(&about, "createdAtMs");
    t.folder = project.clone().unwrap_or_default();
    t.clock = started;

    // The other blobs of the CLI only name these, and are written with them.
    let mut messages = conn.prepare(match cli {
        true => "SELECT id, data FROM blobs WHERE hex(substr(data, 1, 1)) = '7B' ORDER BY rowid",
        false => {
            "SELECT b.key, b.value FROM cursorDiskKV p
             CROSS JOIN cursorDiskKV b ON b.key = 'agentKv:blob:' || lower(hex(p.value))
             WHERE p.key >= 'agentHost:prompt:' AND p.key < 'agentHost:prompt;' ORDER BY p.key"
        }
    })?;
    // After an edited prompt or a summary, the app lists the messages it kept again.
    let mut seen = HashSet::new();
    let mut rows = messages.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(0)?;
        match serde_json::from_slice(row.get_ref(1)?.as_bytes()?) {
            Ok(message) if seen.insert(name) => t.message(&message),
            Ok(_) => {}
            Err(e) => errors.add(|| format!("{id}: {e}")),
        }
    }
    let Some(started) = started.or(t.first) else {
        return Ok(None);
    };
    let updated = millis_at(&about, "updatedAtMs").max(t.clock);
    let title = str_at(&about, "title").filter(|n| !n.is_empty());
    Ok(Some(Session {
        key: key(id),
        project,
        title: title.map(str::to_owned).or(t.first_prompt),
        started,
        updated: updated.map_or(started, |u| u.max(started)),
        parent,
        subagent: None,
        returned_tokens: t.last_text.filter(|_| t.subagent),
        loaded: vec![],
        used: None,
        events: t.events,
    }))
}

/// What the CLI says about a chat: JSON, written in hexadecimal.
fn cli_head(conn: &Connection) -> rusqlite::Result<Value> {
    let text: Option<String> = conn
        .query_row(
            "SELECT CAST(value AS TEXT) FROM meta WHERE key = '0'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let text = text.unwrap_or_default();
    let digits: Vec<u32> = text.chars().filter_map(|c| c.to_digit(16)).collect();
    let bytes: Vec<u8> = digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| (pair[0] * 16 + pair[1]) as u8)
        .collect();
    Ok(serde_json::from_slice(&bytes).unwrap_or_default())
}

fn item(conn: &Connection, name: &str) -> rusqlite::Result<Option<Value>> {
    let value = conn
        .query_row("SELECT value FROM ItemTable WHERE key = ?1", [name], |r| {
            Ok(serde_json::from_slice(r.get_ref(0)?.as_bytes()?).ok())
        })
        .optional()?;
    Ok(value.flatten())
}

/// The chat that started this one, which only the database beside all the chats says.
fn app_parent(folder: &Path, copy: &Path, id: &str) -> Option<SessionKey> {
    let shared = folder.parent()?.parent()?.join("data.sqlite");
    if !shared.is_file() {
        return None;
    }
    let shared = Snapshot::take(&shared, copy.parent()?).ok()?;
    let (tables, conn) = open_db(shared.db()).ok()?;
    if !tables.contains("ItemTable") {
        return None;
    }
    let about = item(&conn, &format!("agentHostDaemon:execConfig:{id}")).ok()??;
    let parent = about.pointer("/parent/parentSessionId")?.as_str()?;
    (parent != id && !parent.is_empty()).then(|| key(parent))
}

#[derive(Default)]
struct Messages {
    folder: PathBuf,
    model: String,
    subagent: bool,
    /// When the chat was copied here: what came before is read from where it was.
    copied: Option<DateTime<Utc>>,
    /// The time of the last prompt, and the time its commands took since: a message has no time of
    /// its own.
    clock: Option<DateTime<Utc>>,
    first: Option<DateTime<Utc>>,
    events: Vec<Event>,
    first_prompt: Option<String>,
    last_text: Option<u64>,
    /// Tools without a result yet.
    open: HashMap<String, usize>,
}

impl Messages {
    fn message(&mut self, message: &Value) {
        let content = message.get("content");
        let options = message.pointer("/providerOptions/cursor");
        let options = options.unwrap_or(&Value::Null);
        if options.get("isSummary") == Some(&true.into()) {
            if !matches!(self.events.last(), None | Some(Event::Compaction { .. })) {
                self.events.push(Event::Compaction { ts: self.clock });
            }
            return;
        }
        match str_at(message, "role") {
            Some("user") => self.prompt(&content_text(content), options),
            _ if self.copied.is_some() => {}
            Some("assistant") => self.answer(message, options),
            Some("tool") => {
                let result = options.get("highLevelToolCallResult");
                let blocks = content.and_then(Value::as_array);
                for block in blocks.into_iter().flatten() {
                    self.result(block, result.unwrap_or(&Value::Null));
                }
            }
            _ => {}
        }
    }

    fn prompt(&mut self, text: &str, options: &Value) {
        let typed = text.split_once("<user_query>").map(|(_, rest)| {
            let end = rest.rfind("</user_query>").unwrap_or(rest.len());
            rest[..end].trim()
        });
        // Cursor adds what it knows about the project and the machine as messages of the user.
        if typed.is_none() && options.get("requestId").is_none() {
            return;
        }
        let ts = prompt_time(text);
        if let Some(copied) = self.copied {
            // A prompt only gives its minute.
            if ts.is_none_or(|ts| ts < copied) {
                return;
            }
            self.copied = None;
        }
        self.clock = ts.max(self.clock);
        self.first = self.first.or(ts);
        let typed = typed.filter(|t| !self.subagent && !t.is_empty());
        self.first_prompt = self.first_prompt.take().or_else(|| first_line(typed?));
        self.events.push(Event::Prompt {
            ts: self.clock,
            text: typed.map(str::to_owned),
        });
    }

    fn answer(&mut self, message: &Value, options: &Value) {
        let blocks = message.get("content").and_then(Value::as_array);
        let blocks = blocks.map(Vec::as_slice).unwrap_or_default();
        let named = blocks
            .iter()
            .map(|b| model(b.pointer("/providerOptions/cursor/modelName")))
            .find(|name| !name.is_empty());
        self.model = named.unwrap_or(std::mem::take(&mut self.model));
        let id = str_at(options, "modelProviderMessageId").or_else(|| str_at(message, "id"));
        self.events.push(Event::Call(Call {
            id: id.map(|id| format!("cur {id}")),
            ts: self.clock,
            model: self.model.clone(),
            usage: None,
        }));
        for block in blocks {
            match str_at(block, "type") {
                Some("text") => self.last_text = str_at(block, "text").map(estimate_tokens),
                Some("tool-call") => {
                    if let Some(id) = str_at(block, "toolCallId") {
                        self.open.insert(id.to_owned(), self.events.len());
                    }
                    let name = str_at(block, "toolName").unwrap_or("tool");
                    let args = block.get("args").unwrap_or(&Value::Null);
                    let mut tool = asked(name, args, &self.folder);
                    tool.started = self.clock;
                    self.events.push(Event::Tool(tool));
                }
                _ => {}
            }
        }
    }

    fn result(&mut self, block: &Value, about: &Value) {
        let place = str_at(block, "toolCallId").and_then(|id| self.open.remove(id));
        let Some(Event::Tool(tool)) = place.and_then(|at| self.events.get_mut(at)) else {
            return;
        };
        let text = str_at(block, "result").map(str::to_owned);
        let text = text.unwrap_or_else(|| content_text(block.get("experimental_content")));
        tool.output_tokens = estimate_tokens(&text);
        let output = about.get("output").unwrap_or(&Value::Null);
        let success = output.get("success").unwrap_or(&Value::Null);
        let failure = output.get("failure").unwrap_or(&Value::Null);
        let refused = ["rejected", "permissionDenied"];
        let exit = [success, failure].map(|v| v.get("exitCode").and_then(Value::as_i64));
        tool.outcome = if refused.iter().any(|k| output.get(*k).is_some()) {
            Outcome::Rejected
        } else if about.get("isError") == Some(&true.into())
            || !failure.is_null()
            || exit.into_iter().flatten().any(|e| e != 0)
        {
            Outcome::Failed
        } else {
            Outcome::Ok
        };
        if tool.outcome == Outcome::Failed {
            tool.error = Some(text);
        }
        tool.background = output.get("isBackground") == Some(&true.into());
        match tool.kind {
            ToolKind::Shell => {
                let ms = |v: &Value| v.get("executionTime").and_then(Value::as_i64);
                let took = ms(success).or_else(|| ms(failure)).filter(|ms| *ms >= 0);
                if let Some((clock, ms)) = self.clock.zip(took).filter(|_| !tool.background) {
                    tool.started = Some(clock);
                    tool.ended = clock.checked_add_signed(TimeDelta::milliseconds(ms));
                    self.clock = tool.ended.or(self.clock);
                }
            }
            ToolKind::Read => {
                let line = |v: &Value, key: &str| v.get(key).and_then(Value::as_u64);
                tool.total_lines = line(success, "totalLines").filter(|n| *n > 0);
                let shown = success.get("readRange").and_then(|r| {
                    Some((line(r, "startLine")?, line(r, "endLine")?)).filter(|(a, b)| b >= a)
                });
                if let Some((from, to)) = shown {
                    let all = from <= 1 && tool.total_lines.is_some_and(|n| to >= n);
                    tool.range = match all {
                        true => LineRange::Whole,
                        false => LineRange::Lines(from, to),
                    };
                }
            }
            ToolKind::Edit => {
                let text = |key: &str| str_at(success, key);
                if let Some((before, after)) =
                    text("beforeFullFileContent").zip(text("afterFullFileContent"))
                {
                    tool.replaced = vec![Replaced::new(before, after)];
                }
            }
            ToolKind::Search => {
                let found = success.get("totalFiles").and_then(Value::as_u64);
                tool.found_nothing = tool.outcome == Outcome::Ok && found == Some(0);
            }
            _ => {}
        }
    }
}

/// A tool as the model asked for it.
fn asked(name: &str, args: &Value, folder: &Path) -> ToolCall {
    if matches!(name, "CallDynamicTool" | "CallMcpTool") {
        let server = str_at(args, "namespace").or_else(|| str_at(args, "server"));
        if let Some((server, tool)) = server.zip(str_at(args, "toolName")) {
            // One of Cursor's own tools, or that of an MCP server.
            return match server {
                "cursor" => asked(tool, args.get("arguments").unwrap_or(&Value::Null), folder),
                _ => ToolCall::new(format!("mcp__{server}__{tool}"), ToolKind::Mcp),
            };
        }
    }
    let mut tool = ToolCall::new(name, kind(name));
    ask(&mut tool, &[args], folder);
    if let Some((old, new)) = str_at(args, "old_string").zip(str_at(args, "new_string")) {
        tool.replaced = vec![Replaced::new(old, new)];
    }
    tool
}

/// `<timestamp>Thursday, Sep 3, 2026, 6:52 AM (UTC-7)</timestamp>`, before what the user typed.
fn prompt_time(text: &str) -> Option<DateTime<Utc>> {
    static TIME: OnceLock<Regex> = OnceLock::new();
    let time = TIME.get_or_init(|| {
        Regex::new(r"<timestamp>\w+, (\w+ \d+, \d+, \d+:\d+ [AP]M) \(UTC(?:([+-])(\d+)(?::(\d+))?)?\)</timestamp>")
            .expect("a valid pattern")
    });
    let found = time.captures(text)?;
    let local = NaiveDateTime::parse_from_str(&found[1], "%b %d, %Y, %I:%M %p").ok()?;
    let part = |n: usize| found.get(n).and_then(|m| m.as_str().parse::<i32>().ok());
    let offset = part(3).unwrap_or(0) * 3600 + part(4).unwrap_or(0) * 60;
    let sign = match found.get(2).map(|m| m.as_str()) {
        Some("-") => -1,
        _ => 1,
    };
    let zone = FixedOffset::east_opt(sign * offset)?;
    let time = local.and_local_timezone(zone).single()?;
    Some(time.with_timezone(&Utc))
}
