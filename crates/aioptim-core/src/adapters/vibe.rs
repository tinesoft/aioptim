//! Mistral Vibe (`vib`): one folder per session, in `~/.vibe/logs/session/`.
//!
//! See `.scratch/aioptim/research/harness-store-mistral-vibe.md`. Since version 3 it is
//! `unified/<session>/`: the file `CURRENT` names a generation, whose manifest names the file with
//! the session's state and the chunks with its history. Version 2 wrote
//! `session_<time>_<id>/messages.jsonl`. Both record one sum of tokens for the session.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use flate2::read::GzDecoder;
use serde_json::Value;

use super::common::{content_text, entries, parse_ts, records, str_at, u64_at, ParseErrors};
use super::events::Events;
use super::{Adapter, AdapterWarning, ReadFile, StoreFile};
use crate::model::{
    Call, Event, HarnessId, LineRange, Outcome, Session, ToolCall, ToolKind, Usage,
};
use crate::Env;

pub(crate) struct Vibe;

const FORMAT: &str = "mistral.vibe.unified-session-store/v1";
/// The latest that Vibe 3.2 reads. It goes up when an older reader must not read the store.
const FORMAT_MINOR: u64 = 12;

impl Adapter for Vibe {
    fn harness(&self) -> HarnessId {
        HarnessId::Vib
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        let under_home = |path: &str| match path.strip_prefix("~/") {
            Some(rest) => env.home().join(rest),
            None => PathBuf::from(path),
        };
        let home = env
            .var("VIBE_HOME")
            .map_or_else(|| env.home().join(".vibe"), under_home);
        let mut stores = vec![home.join("logs/session")];
        // Sessions written before the setting changed stay where they were.
        let config = fs::read_to_string(home.join("config.toml")).unwrap_or_default();
        let config = config.parse::<toml::Table>().unwrap_or_default();
        let dir = config
            .get("session_logging")
            .and_then(|s| s.get("save_dir"));
        let dir = dir.and_then(|d| d.as_str()).filter(|d| !d.is_empty());
        if let Some(dir) = dir.map(under_home) {
            if dir.is_absolute() && !stores.contains(&dir) {
                stores.push(dir);
            }
        }
        stores
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        let mut files = vec![];
        for store in self.stores(env) {
            for dir in entries(&store.join("unified")) {
                files.push(dir.join("CURRENT"));
            }
            for dir in entries(&store) {
                files.push(dir.join("messages.jsonl"));
            }
        }
        files.retain(|f| f.is_file());
        files
            .into_iter()
            .map(|path| {
                let meta = path.with_file_name("meta.json");
                StoreFile::file(path).with(vec![meta])
            })
            .collect()
    }

    fn read(&self, file: &StoreFile, _: &Path, _: Option<&HashSet<&str>>) -> ReadFile {
        let mut out = ReadFile::default();
        let meta = json(&file.path.with_file_name("meta.json")).unwrap_or_default();
        if file.path.ends_with("messages.jsonl") {
            let text = match fs::read(&file.path) {
                Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                Err(e) => return ReadFile::unreadable(&file.path, e.to_string()),
            };
            let mut old = Reader::new(&meta);
            out.warnings.extend(records(&text, |v| old.message(v)));
            out.sessions.extend(old.finish_messages(&file.path, &meta));
            return out;
        }
        // Vibe can move to another generation, and delete this one, in between.
        let state = current(&file.path).or_else(|_| current(&file.path));
        match state {
            Ok(State::Read { state, history }) => {
                let mut reader = Reader::new(&meta);
                for entry in &history {
                    reader.entry(entry);
                }
                out.sessions
                    .extend(reader.finish_entries(&state, &history, &meta));
            }
            Ok(State::Unknown(what)) => {
                out.warnings.push(AdapterWarning::UnknownFormat { what });
            }
            Err(e) => {
                let mut errors = ParseErrors::default();
                errors.add(|| e.to_string());
                out.warnings.extend(errors.warning());
            }
        }
        out
    }
}

enum State {
    Read {
        /// The session itself: its id, title and tokens.
        state: Value,
        history: Vec<Value>,
    },
    Unknown(String),
}

fn json(path: &Path) -> io::Result<Value> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

/// What the generation that `CURRENT` names has. What a running turn has added since is in a
/// journal, which Vibe folds into a new generation when the turn ends.
fn current(path: &Path) -> io::Result<State> {
    let pointer = json(path)?;
    let format = str_at(&pointer, "store_format").unwrap_or_default();
    let minor = u64_at(&pointer, "store_format_minor");
    if format != FORMAT || minor > FORMAT_MINOR {
        return Ok(State::Unknown(format!("store {format}, minor {minor}")));
    }
    if let Some(layout) = str_at(&pointer, "layout") {
        return Ok(State::Unknown(format!("store layout {layout}")));
    }
    let missing = |what: &str| io::Error::new(io::ErrorKind::InvalidData, format!("no {what}"));
    let generation = str_at(&pointer, "generation").ok_or_else(|| missing("generation"))?;
    let session = path.parent().unwrap_or(path);
    let dir = session.join("generations").join(generation);
    let manifest = json(&dir.join("manifest.json"))?;
    let record = manifest.get("projection_state");
    let record = record.ok_or_else(|| missing("projection state"))?;
    let name = str_at(record, "path").unwrap_or("projection-state.json");
    let mut state = json(&dir.join(name))?;
    let mut history = match state.pointer_mut("/snapshot/history/entries") {
        Some(Value::Array(entries)) => std::mem::take(entries),
        _ => vec![],
    };
    let chunks = record.get("chunks").and_then(Value::as_array);
    for digest in chunks.into_iter().flatten().filter_map(Value::as_str) {
        let plain = session.join("chunks").join(format!("{digest}.json"));
        let chunk: Vec<Value> = match File::open(plain.with_extension("json.gz")) {
            Ok(gz) => {
                let mut text = vec![];
                GzDecoder::new(gz).read_to_end(&mut text)?;
                serde_json::from_slice(&text)?
            }
            Err(_) => serde_json::from_slice(&fs::read(plain)?)?,
        };
        history.extend(chunk);
    }
    let state = state.pointer("/snapshot/session").cloned();
    Ok(State::Read {
        state: state.unwrap_or_default(),
        history,
    })
}

struct Reader {
    events: Events,
    cwd: Option<PathBuf>,
    model: String,
    /// When the last tool ended.
    ended: Option<DateTime<Utc>>,
}

impl Reader {
    fn new(meta: &Value) -> Self {
        let cwd = str_at(meta, "origin_directory").or_else(|| {
            meta.pointer("/environment/working_directory")
                .and_then(Value::as_str)
        });
        let config = meta.get("config").unwrap_or(&Value::Null);
        let model = str_at(config, "model_name").or(str_at(config, "active_model"));
        Reader {
            events: Events::default(),
            cwd: cwd.map(PathBuf::from),
            model: model.unwrap_or_default().to_owned(),
            ended: None,
        }
    }

    /// Goes on with the call being recorded, or starts another.
    fn call(&mut self, id: Option<String>, ts: Option<DateTime<Utc>>) {
        let open = self.events.open_call();
        if open.is_none_or(|call| call.model != self.model) {
            self.events.call(Call {
                id,
                ts,
                model: self.model.clone(),
                // Only the session's sum is recorded.
                usage: None,
            });
        }
    }

    /// One entry of a unified session's history.
    fn entry(&mut self, e: &Value) {
        // A fork begins with the messages of the session it left, without their tools.
        let id = str_at(e, "id").unwrap_or_default();
        if id.starts_with("imported-") {
            return;
        }
        let (created, updated) = (ms(e, "createdAt"), ms(e, "updatedAt"));
        self.events.seen(created);
        self.events.seen(updated);
        match str_at(e, "type").unwrap_or_default() {
            "message" => match str_at(e, "role") {
                Some("user") => {
                    let text = content_text(e.get("content"));
                    self.events.prompt(&text, created);
                }
                Some("assistant") => self.call(None, updated),
                _ => {}
            },
            "reasoning" => self.call(None, updated),
            "effect" => self.effect(e, created, updated),
            "checkpoint" => match str_at(e, "kind") {
                Some("compaction") => {
                    let failed = e.pointer("/details/error").is_some_and(|e| !e.is_null());
                    if !failed && str_at(e, "generationStatus") == Some("completed") {
                        self.events.compaction(updated);
                    }
                }
                Some("model_change") => {
                    let model = e.pointer("/details/model").and_then(Value::as_str);
                    self.model = model.unwrap_or_default().to_owned();
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// A tool call and its result, in one entry.
    fn effect(
        &mut self,
        e: &Value,
        created: Option<DateTime<Utc>>,
        updated: Option<DateTime<Utc>>,
    ) {
        // Tools of one response start before any of them has ended.
        let together = matches!(self.events.list.last(), Some(Event::Tool(_)))
            && self
                .ended
                .zip(created)
                .is_some_and(|(end, start)| start < end);
        if !together {
            self.call(None, created);
        }
        let null = Value::Null;
        let detail = e.get("detail").unwrap_or(&null);
        let name = str_at(detail, "toolName").unwrap_or("tool");
        let input = detail.get("input").unwrap_or(&null);
        let mut tool = tool(name, input, self.cwd.as_deref());

        let state = e.get("state").unwrap_or(&null);
        let output = state.get("output").unwrap_or(&null);
        let result = output.get("structured_content").unwrap_or(&null);
        let outcome = match str_at(state, "status").unwrap_or_default() {
            "completed"
                if result
                    .get("returncode")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    != 0 =>
            {
                Outcome::Failed
            }
            "completed" => Outcome::Ok,
            "failed" => match state.pointer("/error/code").and_then(Value::as_str) {
                Some("tool_denied") => Outcome::Rejected,
                _ => Outcome::Failed,
            },
            "skipped" | "cancelled" => Outcome::Rejected,
            _ => Outcome::Unknown,
        };
        if outcome != Outcome::Unknown {
            let mut text = content_text(output.get("content"));
            if text.is_empty() {
                text = match (str_at(result, "stdout"), str_at(result, "stderr")) {
                    (None, None) if result.is_null() => String::new(),
                    (None, None) => result.to_string(),
                    (out, err) => [out, err].into_iter().flatten().collect(),
                };
            }
            if text.is_empty() {
                let message = state.pointer("/error/message").and_then(Value::as_str);
                text = message.unwrap_or_default().to_owned();
            }
            tool.answered(&text, outcome, updated);
            let matches = result.get("match_count").and_then(Value::as_u64);
            tool.found_nothing |= tool.kind == ToolKind::Search && matches == Some(0);
            // The time an answer from the user took is in between.
            if str_at(state, "approvalSource") != Some("user") {
                tool.started = created;
            }
            self.ended = self.ended.max(updated);
        }
        if tool.kind == ToolKind::Read {
            let read = |key: &str| result.get(key).and_then(Value::as_u64);
            let cut = result.get("was_truncated").and_then(Value::as_bool) == Some(true);
            let part = ["offset", "limit"].iter().any(|k| input.get(k).is_some());
            // The offset counts from 0.
            if let (true, Some(from), Some(n)) = (cut || part, read("offset"), read("lines_read")) {
                tool.range = LineRange::Lines(from + 1, from.saturating_add(n));
            }
            if !(cut || part) {
                tool.total_lines = read("lines_read");
            }
        }
        self.events.ask(None, tool);
    }

    /// One message of a session from version 2.
    fn message(&mut self, m: &Value) {
        let text = content_text(m.get("content"));
        if str_at(m, "context_boundary") == Some("compaction") {
            self.events.compaction(None);
        }
        match str_at(m, "role").unwrap_or_default() {
            "user" if m.get("injected").and_then(Value::as_bool) != Some(true) => {
                self.events.prompt(&text, None);
            }
            "assistant" => {
                self.events.call(Call {
                    id: str_at(m, "message_id").map(|id| format!("vib {id}")),
                    model: self.model.clone(),
                    ..Call::default()
                });
                let calls = m.get("tool_calls").and_then(Value::as_array);
                for call in calls.into_iter().flatten() {
                    let function = call.get("function").unwrap_or(&Value::Null);
                    let input = str_at(function, "arguments").unwrap_or_default();
                    let input: Value = serde_json::from_str(input).unwrap_or_default();
                    let name = str_at(function, "name").unwrap_or("tool");
                    let mut tool = tool(name, &input, self.cwd.as_deref());
                    let number = |key: &str| input.get(key).and_then(Value::as_u64);
                    let (from, count) = (number("offset"), number("limit"));
                    if tool.kind == ToolKind::Read && (from.is_some() || count.is_some()) {
                        let from = from.unwrap_or(1);
                        let to = count.map_or(u64::MAX, |n| from.saturating_add(n) - 1);
                        tool.range = LineRange::Lines(from, to);
                    }
                    self.events.ask(str_at(call, "id"), tool);
                }
            }
            "tool" => {
                let tool = str_at(m, "tool_call_id").and_then(|id| self.events.tool(id));
                let Some(tool) = tool else { return };
                let error = text
                    .strip_prefix("<tool_error>")
                    .map(|t| t.trim_end().trim_end_matches("</tool_error>"));
                let outcome = match error {
                    _ if text.contains("<user_cancellation>") => Outcome::Rejected,
                    Some(e) if e.contains(" was denied by ") => Outcome::Rejected,
                    Some(_) => Outcome::Failed,
                    None => Outcome::Ok,
                };
                tool.answered(error.unwrap_or(&text), outcome, None);
                tool.found_nothing |=
                    tool.kind == ToolKind::Search && text.lines().any(|l| l == "match_count: 0");
            }
            _ => {}
        }
    }

    fn finish_entries(self, state: &Value, history: &[Value], meta: &Value) -> Option<Session> {
        let id = str_at(state, "id")
            .or(str_at(meta, "session_id"))?
            .to_owned();
        let title = str_at(state, "title").or(str_at(meta, "title"));
        let title = title.map(str::to_owned);
        // A fork has a parent too, but it is a session of its own.
        let first = history.first().and_then(|e| str_at(e, "id"));
        let fork = first.is_some_and(|id| id.starts_with("imported-"));
        let parent = str_at(state, "parentSessionId").filter(|_| !fork);
        let parent = parent.map(str::to_owned);
        let tokens = state.get("tokenUsage").unwrap_or(&Value::Null);
        let usage = usage(tokens, ["inputTokens", "cachedInputTokens", "outputTokens"]);
        self.finish(id, title, parent, usage)
    }

    fn finish_messages(mut self, path: &Path, meta: &Value) -> Option<Session> {
        for key in ["start_time", "end_time"] {
            self.events.seen(str_at(meta, key).and_then(parse_ts));
        }
        if self.events.last_ts.is_none() {
            let written = fs::metadata(path).and_then(|m| m.modified()).ok();
            self.events.seen(written.map(DateTime::<Utc>::from));
        }
        let id = str_at(meta, "session_id")?.to_owned();
        let title = str_at(meta, "title").map(str::to_owned);
        let tokens = meta.get("stats").unwrap_or(&Value::Null);
        let usage = usage(
            tokens,
            [
                "session_prompt_tokens",
                "session_cached_tokens",
                "session_completion_tokens",
            ],
        );
        self.finish(id, title, None, usage)
    }

    fn finish(
        mut self,
        id: String,
        title: Option<String>,
        parent: Option<String>,
        usage: Option<Usage>,
    ) -> Option<Session> {
        if let Some(usage) = usage {
            let model = self.events.only_model().unwrap_or_default();
            self.events.list.push(Event::Total { model, usage });
        }
        self.events
            .session(HarnessId::Vib, id, self.cwd, title, parent)
    }
}

fn ms(e: &Value, key: &str) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_millis(e.get(key)?.as_i64()?)
}

/// The input has the cached tokens in it.
fn usage(u: &Value, [input, cached, output]: [&str; 3]) -> Option<Usage> {
    let usage = Usage {
        input: u64_at(u, input).saturating_sub(u64_at(u, cached)),
        output: u64_at(u, output),
        cache_read: u64_at(u, cached),
        ..Usage::default()
    };
    (usage != Usage::default()).then_some(usage)
}

fn tool(name: &str, input: &Value, cwd: Option<&Path>) -> ToolCall {
    // `<group>.<tool>`; version 2 had no groups.
    let own = name.strip_prefix("file_system.").unwrap_or(name);
    let kind = match own {
        "read_file" => ToolKind::Read,
        "grep" => ToolKind::Search,
        "edit" | "write_file" | "search_replace" => ToolKind::Edit,
        "bash" | "process.start" => ToolKind::Shell,
        "task" | "agents.spawn" => ToolKind::Subagent,
        _ if own.starts_with("mcp_") || own.starts_with("connector_") => ToolKind::Mcp,
        _ => ToolKind::Other,
    };
    let mut tool = ToolCall::new(own, kind);
    tool.about(str_at(input, "path").or(str_at(input, "file_path")), cwd);
    tool.replaces(input);
    if kind == ToolKind::Shell {
        tool.command = str_at(input, "command").map(str::to_owned);
        tool.background = own == "process.start";
    }
    tool
}
