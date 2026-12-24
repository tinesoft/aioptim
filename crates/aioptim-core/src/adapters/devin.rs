//! Devin (`dvn`): the database of its command line, which holds every session.
//!
//! See `.scratch/aioptim/research/harness-store-devin.md`. The messages of a session form a tree.
//! What the model sees now is one branch of it, the main chain. Most messages are off that chain:
//! retries, answers the user went back from and subagents. Those cost tokens too, so they count,
//! but only the main chain says what happened.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use super::common::{
    content_text, hunks, open_db, parse_ts, patched, str_at, xdg_data, ParseErrors,
};
use super::events::Events;
use super::{Adapter, AdapterWarning, ReadFile, StoreFile};
use crate::model::{
    Call, Event, HarnessId, LineRange, Outcome, Session, ToolCall, ToolKind, Usage,
};
use crate::Env;

pub(crate) struct Devin;

const DATABASE: &str = "sessions.db";
/// The model name of a request that writes the summary of a compaction.
const COMPACTOR: &str = "compactor";

impl Adapter for Devin {
    fn harness(&self) -> HarnessId {
        HarnessId::Dvn
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        let mut data = vec![xdg_data(env)];
        data.extend(env.var("APPDATA").map(PathBuf::from));
        let moved = env.var("DEVIN_SESSIONS_DIR").map(PathBuf::from);
        // The air-gapped build has a folder of its own.
        let own = data
            .iter()
            .flat_map(|data| ["cli", "cli-federal"].map(|build| data.join("devin").join(build)));
        moved.into_iter().chain(own).collect()
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        let files = self.stores(env).into_iter().map(|dir| dir.join(DATABASE));
        files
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
        if !tables.contains("sessions") || !tables.contains("message_nodes") {
            unknown("no session tables".to_owned());
            return out;
        }
        let mut errors = ParseErrors::default();
        match read_sessions(&conn, only, &mut errors) {
            Ok(sessions) => out.sessions = sessions,
            Err(e) => unknown(format!("session tables: {e}")),
        }
        out.warnings.extend(errors.warning());
        out
    }
}

/// Whole seconds; the database could hold milliseconds in some versions.
fn time(n: i64) -> Option<DateTime<Utc>> {
    if n > 10_000_000_000 {
        DateTime::from_timestamp_millis(n)
    } else {
        DateTime::from_timestamp(n, 0)
    }
}

fn read_sessions(
    conn: &Connection,
    only: Option<&HashSet<&str>>,
    errors: &mut ParseErrors,
) -> rusqlite::Result<Vec<Session>> {
    let mut heads = conn.prepare(
        "SELECT id, working_directory, model, title, created_at, last_activity_at, main_chain_id
         FROM sessions WHERE hidden = 0 ORDER BY created_at, id",
    )?;
    let mut rows = heads.query([])?;
    let mut sessions = vec![];
    // A fork can have the requests of the session it left.
    let mut counted = HashSet::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        if only.is_some_and(|ids| !ids.contains(id.as_str())) {
            continue;
        }
        let text = |at: usize| -> rusqlite::Result<Option<String>> {
            Ok(row.get::<_, Option<String>>(at)?.filter(|t| !t.is_empty()))
        };
        let folder = text(1)?.map(PathBuf::from);
        let mut reader = Reader {
            events: Events::default(),
            cwd: folder.clone(),
            model: text(2)?.unwrap_or_default(),
            compactions: vec![],
            counted: &mut counted,
        };
        for at in [4, 5] {
            reader
                .events
                .seen(row.get::<_, Option<i64>>(at)?.and_then(time));
        }
        reader.read(conn, &id, row.get(6)?, errors)?;
        let events = reader.events;
        sessions.extend(events.session(HarnessId::Dvn, id, folder, text(3)?, None));
    }
    Ok(sessions)
}

/// What a request to the model used, without its text.
struct Request {
    id: Option<String>,
    ts: Option<DateTime<Utc>>,
    model: String,
    usage: Option<Usage>,
}

struct Reader<'a> {
    events: Events,
    cwd: Option<PathBuf>,
    /// The session's, for a request that names none.
    model: String,
    /// When the context was compacted, the last one first.
    compactions: Vec<DateTime<Utc>>,
    /// The requests counted so far, in every session.
    counted: &'a mut HashSet<String>,
}

impl Reader<'_> {
    fn read(
        &mut self,
        conn: &Connection,
        session: &str,
        tip: Option<i64>,
        errors: &mut ParseErrors,
    ) -> rusqlite::Result<()> {
        // The database can take gigabytes, so the text of a message is read only on the main chain.
        let mut nodes = conn.prepare_cached(
            "SELECT node_id, parent_node_id, CASE WHEN json_valid(chat_message)
                AND json_extract(chat_message, '$.role') = 'assistant'
                THEN json_extract(chat_message, '$.metadata') END
             FROM message_nodes WHERE session_id = ?1 ORDER BY node_id",
        )?;
        let mut parents: HashMap<i64, Option<i64>> = HashMap::new();
        let mut order = vec![];
        let mut requests: HashMap<i64, Request> = HashMap::new();
        let mut rows = nodes.query([session])?;
        while let Some(row) = rows.next()? {
            let node: i64 = row.get(0)?;
            parents.insert(node, row.get(1)?);
            order.push(node);
            if let Some(about) = row.get::<_, Option<String>>(2)? {
                let about = serde_json::from_str(&about).unwrap_or_default();
                requests.insert(node, self.request(&about));
            }
        }
        let mut compactions: Vec<_> = requests
            .values()
            .filter(|r| r.model == COMPACTOR)
            .filter_map(|r| r.ts)
            .collect();
        compactions.sort_unstable_by(|a, b| b.cmp(a));
        self.compactions = compactions;

        // From the end of the main chain back to its start. Without one, every message counts.
        let mut chain = vec![];
        let mut seen = HashSet::new();
        let mut at = tip;
        while let Some(node) = at.filter(|n| parents.contains_key(n) && seen.insert(*n)) {
            chain.push(node);
            at = parents[&node];
        }
        chain.reverse();
        if chain.is_empty() {
            chain.clone_from(&order);
        }
        let mut message = conn.prepare_cached(
            "SELECT chat_message FROM message_nodes WHERE session_id = ?1 AND node_id = ?2",
        )?;
        let on_chain: HashSet<i64> = chain.iter().copied().collect();
        for node in chain {
            let text: Option<String> = message
                .query_row((session, node), |r| r.get(0))
                .optional()?;
            match serde_json::from_str(&text.unwrap_or_default()) {
                Ok(message) => self.message(&message, requests.remove(&node)),
                Err(e) => errors.add(|| format!("message {node}: {e}")),
            }
        }
        for node in order.iter().filter(|n| !on_chain.contains(n)) {
            if let Some(request) = requests.remove(node) {
                self.total(request);
            }
        }
        Ok(())
    }

    fn request(&self, about: &Value) -> Request {
        let own = str_at(about, "generation_model");
        // Some are only a number inside Devin.
        let own = own.filter(|m| !m.is_empty() && !m.starts_with("MODEL_"));
        Request {
            id: str_at(about, "request_id").map(str::to_owned),
            ts: str_at(about, "created_at").and_then(parse_ts),
            model: model(own.unwrap_or(&self.model)),
            usage: about.get("metrics").and_then(usage),
        }
    }

    /// Whether the request is counted for the first time: each retry is a message of its own.
    fn first(&mut self, request: &Request) -> bool {
        let id = request.id.as_ref();
        id.is_none_or(|id| self.counted.insert(id.clone()))
    }

    /// Counts a request that says nothing of what happened on the main chain.
    fn total(&mut self, request: Request) {
        if let (true, Some(usage)) = (self.first(&request), request.usage) {
            let model = request.model;
            self.events.list.push(Event::Total { model, usage });
        }
    }

    /// One message of the main chain.
    fn message(&mut self, message: &Value, request: Option<Request>) {
        match str_at(message, "role").unwrap_or_default() {
            "user" => {
                // Devin writes some itself, as to keep the cache warm.
                let own = message.pointer("/metadata/is_user_input");
                if own.and_then(Value::as_bool) == Some(true) {
                    let text = content_text(message.get("content"));
                    self.events.prompt(&text, None);
                }
            }
            "assistant" => {
                let Some(request) = request else { return };
                let ts = request.ts;
                while let Some(at) = self.compactions.pop_if(|at| ts.is_some_and(|ts| *at <= ts)) {
                    self.events.compaction(Some(at));
                }
                if request.model == COMPACTOR {
                    self.total(request);
                    return;
                }
                self.events.seen(ts);
                self.first(&request);
                self.events.call(Call {
                    id: request.id.map(|id| format!("dvn {id}")),
                    ts,
                    model: request.model,
                    usage: request.usage,
                });
                let tools = message.get("tool_calls").and_then(Value::as_array);
                for ask in tools.into_iter().flatten() {
                    let name = str_at(ask, "name").unwrap_or("tool");
                    let input = ask.get("arguments").unwrap_or(&Value::Null);
                    let mut tool = tool(name, input, self.cwd.as_deref());
                    tool.started = ts;
                    self.events.ask(str_at(ask, "id"), tool);
                }
            }
            "tool" => {
                let id = str_at(message, "tool_call_id").unwrap_or_default();
                if let Some(tool) = self.events.tool(id) {
                    // Whether it failed, and when it ended, isn't recorded.
                    let text = content_text(message.get("content"));
                    tool.answered(&text, Outcome::Ok, None);
                }
            }
            _ => {}
        }
    }
}

/// A model as its provider names it: Devin writes `gpt-5-5-high` for `gpt-5.5` at high effort.
fn model(name: &str) -> String {
    let efforts = ["-xhigh", "-high", "-medium", "-low"];
    let name = efforts
        .iter()
        .find_map(|e| name.strip_suffix(e))
        .unwrap_or(name);
    let parts: Vec<&str> = name.splitn(4, '-').collect();
    let number = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    match parts[..] {
        ["gpt", major, minor, ..] if number(major) && minor.len() == 1 && number(minor) => {
            let rest = parts.get(3).map(|r| format!("-{r}")).unwrap_or_default();
            format!("gpt-{major}.{minor}{rest}")
        }
        _ => name.to_owned(),
    }
}

/// The input leaves out the cached tokens.
fn usage(metrics: &Value) -> Option<Usage> {
    let number = |key: &str| metrics.get(key).and_then(Value::as_u64).unwrap_or(0);
    let usage = Usage {
        input: number("input_tokens"),
        output: number("output_tokens"),
        cache_read: number("cache_read_tokens"),
        cache_write: number("cache_creation_tokens"),
        cache_write_1h: 0,
    };
    (usage != Usage::default()).then_some(usage)
}

fn kind(name: &str) -> ToolKind {
    match name {
        "read" | "read_file" | "notebook_read" => ToolKind::Read,
        "write" | "edit" | "apply_patch" | "notebook_edit" => ToolKind::Edit,
        "exec" => ToolKind::Shell,
        "grep" | "glob" => ToolKind::Search,
        "run_subagent" => ToolKind::Subagent,
        "mcp_call_tool" => ToolKind::Mcp,
        _ if name.starts_with("mcp__") => ToolKind::Mcp,
        _ => ToolKind::Other,
    }
}

fn tool(name: &str, input: &Value, cwd: Option<&Path>) -> ToolCall {
    let mut tool = ToolCall::new(name, kind(name));
    let file = str_at(input, "file_path").or(str_at(input, "path"));
    tool.about(file, cwd);
    tool.replaces(input);
    match tool.kind {
        ToolKind::Shell => tool.command = str_at(input, "command").map(str::to_owned),
        ToolKind::Read => {
            let number = |key: &str| input.get(key).and_then(Value::as_u64);
            let (from, count) = (number("offset"), number("limit"));
            if from.is_some() || count.is_some() {
                let from = from.unwrap_or(1).max(1);
                let to = count.map_or(u64::MAX, |n| from.saturating_add(n).saturating_sub(1));
                tool.range = LineRange::Lines(from, to);
            }
        }
        ToolKind::Edit => {
            if let Some(patch) = str_at(input, "patch").or(str_at(input, "input")) {
                let full = |f: &str| cwd.map_or_else(|| f.into(), |cwd| cwd.join(f));
                tool.changed = patched(patch).map(full).collect();
                // A patch to several files doesn't say here which hunk is whose.
                if tool.changed.len() == 1 {
                    tool.replaced = hunks(patch);
                }
            }
        }
        _ => {}
    }
    tool
}
