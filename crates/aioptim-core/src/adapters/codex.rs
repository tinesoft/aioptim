//! Codex CLI (`cdx`): JSONL "rollouts" under `$CODEX_HOME|~/.codex/`, in `sessions/YYYY/MM/DD/`
//! and the flat `archived_sessions/`, plain or compressed (`.jsonl.zst`).
//!
//! See `.scratch/aioptim/research/harness-store-codex.md` for the records. `response_item` lines
//! hold the calls and tool calls. `event_msg` lines add what those lack: tokens, exit codes and
//! the files a patch changed.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use serde_json::Value;

use super::common::{content_text, entries, first_line, parse_ts, records, str_at, u64_at};
use super::{Adapter, AdapterWarning, ReadFile, StoreFile};
use crate::command;
use crate::model::{
    estimate_tokens, AddOn, Call, Event, HarnessId, LineRange, Outcome, Replaced, Session,
    SessionKey, ToolCall, ToolKind, Usage,
};
use crate::Env;

pub(crate) struct Codex;

const ZST: &str = ".zst";
const ARCHIVED: &str = "archived_sessions";

/// User messages that Codex writes itself.
const INJECTED: &[&str] = &[
    "<environment_context>",
    "<user_instructions>",
    "# AGENTS.md instructions",
    "<turn_aborted>",
    "<subagent_notification>",
    "<user_shell_command>",
    "<codex_internal_context",
    "<goal_context>",
    "<skill>",
    "<image",
    "</image>",
];

impl Adapter for Codex {
    fn harness(&self) -> HarnessId {
        HarnessId::Cdx
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        let root = env
            .var("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| env.home().join(".codex"));
        vec![root.join("sessions"), root.join(ARCHIVED)]
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        let mut files = vec![];
        for store in self.stores(env) {
            walk(&store, &mut files);
        }
        files.into_iter().map(StoreFile::file).collect()
    }

    fn read(&self, file: &StoreFile, _: &Path, _: Option<&HashSet<&str>>) -> ReadFile {
        let mut out = ReadFile::default();
        let text = match load(&file.path) {
            Ok(text) => text,
            Err(e) => return ReadFile::unreadable(&file.path, e.to_string()),
        };
        let mut r = Rollout::default();
        out.warnings.extend(records(&text, |v| r.record(v)));
        let meta = r.meta.take().unwrap_or(Value::Null);
        match str_at(&meta, "history_mode") {
            None | Some("legacy" | "paginated") => {}
            Some(mode) => out.warnings.push(AdapterWarning::UnknownFormat {
                what: format!("history mode {mode}"),
            }),
        }
        let id = str_at(&meta, "id")
            .map(str::to_owned)
            .or_else(|| id_from_name(&file.path));
        let (Some(id), Some(started), Some(updated)) = (id, r.first_ts, r.last_ts) else {
            return out;
        };
        let key = |id: &str| SessionKey {
            harness: HarnessId::Cdx,
            id: id.to_owned(),
        };
        let parent = str_at(&meta, "parent_thread_id").or_else(|| {
            meta.pointer("/source/subagent/thread_spawn/parent_thread_id")
                .and_then(Value::as_str)
        });
        out.sessions.push(Session {
            key: key(&id),
            project: str_at(&meta, "cwd").map(PathBuf::from),
            title: thread_name(&file.path, &id).or(r.first_prompt),
            started,
            updated,
            parent: parent.map(key),
            subagent: None,
            returned_tokens: parent.and(r.last_text),
            loaded: vec![],
            // Skills are only text that the model reads, so just the MCP servers are known.
            used: Some(
                r.events
                    .iter()
                    .filter_map(|e| match e {
                        Event::Tool(t) => AddOn::server_of(&t.name),
                        _ => None,
                    })
                    .collect(),
            ),
            events: r.events,
        });
        out
    }
}

/// Every rollout under `dir`, depth first, in name order.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in entries(dir) {
        let name = entry.file_name().unwrap_or_default().to_string_lossy();
        if entry.is_dir() {
            walk(&entry, out);
        } else if name.starts_with("rollout-")
            && name.strip_suffix(ZST).unwrap_or(&name).ends_with(".jsonl")
        {
            out.push(entry);
        }
    }
}

/// `$CODEX_HOME`, from a rollout in it.
fn root(rollout: &Path) -> Option<&Path> {
    rollout
        .ancestors()
        .find(|a| a.ends_with("sessions") || a.ends_with(ARCHIVED))?
        .parent()
}

/// Reads a rollout. Codex compresses, restores and archives rollouts by renaming them, so one
/// that is gone is looked for where it can be now.
fn load(path: &Path) -> io::Result<String> {
    let gone = match read(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => e,
        done => return done,
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let plain = name.strip_suffix(ZST).unwrap_or(&name);
    let mut folders = vec![path.parent().unwrap_or(path).to_path_buf()];
    if let Some(root) = root(path) {
        folders.push(root.join(ARCHIVED));
        // `rollout-2026-12-09T…` lives in `sessions/2026/12/09`.
        if let Some(date) = plain.get("rollout-".len().."rollout-2026-12-09".len()) {
            folders.push(root.join("sessions").join(date.replace('-', "/")));
        }
    }
    folders
        .iter()
        .flat_map(|f| [f.join(plain), f.join(format!("{plain}{ZST}"))])
        .find_map(|p| read(&p).ok())
        .ok_or(gone)
}

fn read(path: &Path) -> io::Result<String> {
    let mut bytes = fs::read(path)?;
    if path.to_string_lossy().ends_with(ZST) {
        bytes = zstd::decode_all(&bytes[..])?;
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// `rollout-<time>-<uuid>[_<rollout>].jsonl[.zst]` gives `<uuid>`.
fn id_from_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    let stem = name.split(".jsonl").next()?.split('_').next()?;
    let start = stem.len().checked_sub(36)?;
    stem.get(start..).map(str::to_owned)
}

/// The name the user gave a thread: the last one in `session_index.jsonl`.
fn thread_name(rollout: &Path, id: &str) -> Option<String> {
    let index = fs::read_to_string(root(rollout)?.join("session_index.jsonl")).ok()?;
    index
        .lines()
        .rev()
        .filter(|l| l.contains(id))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| str_at(v, "id") == Some(id))
        .and_then(|v| str_at(&v, "thread_name").map(str::to_owned))
}

#[derive(Default)]
struct Rollout {
    meta: Option<Value>,
    events: Vec<Event>,
    first_prompt: Option<String>,
    first_ts: Option<DateTime<Utc>>,
    last_ts: Option<DateTime<Utc>>,
    /// The model of the current turn.
    model: String,
    /// The call whose response is being written: its position, until its tokens are known.
    open: Option<usize>,
    /// A tool of the open call has answered, so the next response is another call.
    answered: bool,
    /// Newer versions write one `token_usage_record` per response, which is exact.
    exact: bool,
    /// The running totals of the last `token_count`; Codex repeats it when nothing was used.
    totals: Option<String>,
    /// Call id to the tool's position in `events`.
    tools: HashMap<String, usize>,
    /// Commands still running, by the terminal session that `write_stdin` names.
    running: HashMap<String, usize>,
    /// The terminal session a `write_stdin` call asked about.
    polls: HashMap<usize, String>,
    /// The folder a command ran in, when it isn't the session's.
    folders: HashMap<usize, PathBuf>,
    /// Commands whose output the model saw only in part.
    cut: HashSet<usize>,
    turn: String,
    /// Size of the last text the model wrote.
    last_text: Option<u64>,
}

impl Rollout {
    fn record(&mut self, r: &Value) {
        let p = r.get("payload").unwrap_or(&Value::Null);
        let kind = str_at(r, "type").unwrap_or_default();
        if kind == "turn_context" {
            if let Some(model) = str_at(p, "model") {
                self.model = model.to_owned();
            }
        }
        if let Some(turn) = str_at(p, "turn_id") {
            self.turn = turn.to_owned();
        }
        // A subagent's rollout can start with a copy of its parent's records.
        let own = |meta: &Value| meta.get("subagent_history_start_ordinal")?.as_u64();
        let inherited = self.meta.as_ref().and_then(own).is_some_and(|first| {
            r.get("ordinal")
                .and_then(Value::as_u64)
                .is_some_and(|n| n < first)
        });
        if inherited {
            return;
        }
        let ts = str_at(r, "timestamp").and_then(parse_ts);
        if let Some(ts) = ts {
            self.first_ts.get_or_insert(ts);
            self.last_ts = self.last_ts.max(Some(ts));
        }
        match kind {
            "session_meta" if self.meta.is_none() => self.meta = Some(p.clone()),
            "response_item" => {
                let copied = r.pointer("/metadata/inherited_user_message") == Some(&true.into());
                self.response_item(p, ts, copied);
            }
            "event_msg" => self.event(p, ts),
            "token_usage_record" => {
                self.exact = true;
                let model = str_at(p, "model").unwrap_or(&self.model).to_owned();
                let id = str_at(p, "response_id").map(str::to_owned);
                self.usage(id, model, p.get("usage"), ts);
            }
            "compacted" => {
                self.open = None;
                self.events.push(Event::Compaction { ts });
            }
            _ => {} // new kinds come often
        }
    }

    /// Something the model wrote: the start of a response, or more of it.
    fn responded(&mut self, ts: Option<DateTime<Utc>>) {
        if let (Some(at), false) = (self.open, self.answered) {
            if let Event::Call(call) = &mut self.events[at] {
                call.ts = ts.or(call.ts);
            }
            return;
        }
        self.open = Some(self.events.len());
        self.answered = false;
        self.events.push(Event::Call(Call {
            id: None,
            ts,
            model: self.model.clone(),
            usage: None,
        }));
    }

    /// The tokens of the open call, or of one that wrote no response, as a compaction does.
    fn usage(
        &mut self,
        id: Option<String>,
        model: String,
        usage: Option<&Value>,
        ended: Option<DateTime<Utc>>,
    ) {
        let usage = usage.map(tokens);
        if let Some(Event::Call(call)) = self.open.take().and_then(|at| self.events.get_mut(at)) {
            call.id = id;
            call.model = model;
            call.usage = usage;
            call.ts = ended.or(call.ts);
            return;
        }
        let call = Event::Call(Call {
            id,
            ts: ended,
            model,
            usage,
        });
        // Older versions count a compaction's tokens after it.
        let after = matches!(self.events.last(), Some(Event::Compaction { .. })) && !self.exact;
        self.events
            .insert(self.events.len() - usize::from(after), call);
    }

    fn token_count(&mut self, info: &Value) {
        let (Some(total), Some(last)) = (
            info.get("total_token_usage"),
            info.get("last_token_usage").filter(|_| !self.exact),
        ) else {
            return;
        };
        let count = |key| u64_at(total, key);
        let totals = format!(
            "{} {} {} {}",
            count("input_tokens"),
            count("cached_input_tokens"),
            count("output_tokens"),
            count("reasoning_output_tokens")
        );
        if self.totals.as_ref() == Some(&totals) {
            return;
        }
        // The same in a copy of the session.
        let id = format!("cdx {} {totals}", self.turn);
        self.totals = Some(totals);
        if u64_at(last, "input_tokens") + u64_at(last, "output_tokens") > 0 {
            // Written once the tools have ended, so its time isn't the call's.
            self.usage(Some(id), self.model.clone(), Some(last), None);
        }
    }

    fn response_item(&mut self, p: &Value, ts: Option<DateTime<Utc>>, copied: bool) {
        let call_id = str_at(p, "call_id");
        match str_at(p, "type").unwrap_or_default() {
            "message" => match str_at(p, "role") {
                Some("assistant") => {
                    self.last_text = Some(estimate_tokens(&content_text(p.get("content"))));
                    self.responded(ts);
                }
                Some("user") if !copied => self.user(p.get("content"), ts),
                _ => {}
            },
            "reasoning" => self.responded(ts),
            "function_call" => {
                let args = str_at(p, "arguments")
                    .and_then(|a| serde_json::from_str(a).ok())
                    .unwrap_or(Value::Null);
                let name = str_at(p, "name").unwrap_or("tool");
                let name = match str_at(p, "namespace") {
                    Some(space) if space.starts_with("mcp__") => {
                        format!("{}__{name}", space.trim_end_matches('_'))
                    }
                    _ => name.to_owned(),
                };
                let tool = self.tool(name, &args);
                let at = self.push(tool, call_id, ts);
                if let Some(folder) = str_at(&args, "workdir") {
                    self.folders.insert(at, folder.into());
                }
                if let Some(session) = args.get("session_id") {
                    self.polls.insert(at, session.to_string());
                }
            }
            "custom_tool_call" => {
                let input = p.get("input").unwrap_or(&Value::Null);
                let tool = self.tool(str_at(p, "name").unwrap_or("tool").to_owned(), input);
                self.push(tool, call_id, ts);
            }
            "local_shell_call" => {
                let action = p.get("action").unwrap_or(&Value::Null);
                let tool = self.tool("local_shell".to_owned(), action);
                self.push(tool, call_id, ts);
            }
            "web_search_call" => {
                self.push(ToolCall::new("web_search", ToolKind::Other), None, ts);
            }
            "function_call_output" | "custom_tool_call_output" => {
                self.answered = true;
                if let Some(&at) = call_id.and_then(|id| self.tools.get(id)) {
                    // Old versions wrap it: `{"content": …, "success": …}`.
                    let output = p.get("output");
                    let output = output.and_then(|o| o.get("content")).or(output);
                    self.output(at, &content_text(output), ts);
                }
            }
            _ => {}
        }
    }

    fn user(&mut self, content: Option<&Value>, ts: Option<DateTime<Utc>>) {
        let one = [content.cloned().unwrap_or_default()];
        let blocks = content.and_then(Value::as_array).map_or(&one[..], |b| b);
        let prompt = blocks.iter().find_map(|b| {
            let text = b.as_str().or_else(|| str_at(b, "text"))?.trim_start();
            (!text.is_empty() && !INJECTED.iter().any(|i| text.starts_with(i))).then_some(text)
        });
        if let Some(text) = prompt {
            self.open = None;
            self.first_prompt = self.first_prompt.take().or_else(|| first_line(text));
            let subagent = self.meta.as_ref().is_some_and(|m| {
                str_at(m, "parent_thread_id").is_some() || m.pointer("/source/subagent").is_some()
            });
            self.events.push(Event::Prompt {
                ts,
                text: (!subagent).then(|| text.to_owned()),
            });
        }
    }

    fn push(&mut self, mut tool: ToolCall, id: Option<&str>, ts: Option<DateTime<Utc>>) -> usize {
        self.responded(ts);
        tool.started = ts;
        let at = self.events.len();
        if let Some(id) = id {
            self.tools.insert(id.to_owned(), at);
        }
        self.events.push(Event::Tool(tool));
        at
    }

    fn tool(&self, name: String, args: &Value) -> ToolCall {
        let kind = match name.as_str() {
            "shell" | "container.exec" | "shell_command" | "exec_command" | "local_shell"
            | "write_stdin" => ToolKind::Shell,
            "apply_patch" => ToolKind::Edit,
            "spawn_agent" => ToolKind::Subagent,
            n if n.starts_with("mcp__") => ToolKind::Mcp,
            _ => ToolKind::Other,
        };
        let mut tool = ToolCall::new(name, kind);
        match kind {
            ToolKind::Shell => {
                tool.command = command_text(args.get("command").or(args.get("cmd")));
            }
            ToolKind::Edit => {
                let patch = args
                    .as_str()
                    .or_else(|| str_at(args, "input"))
                    .or_else(|| str_at(args, "patch"));
                tool.changed = patched(patch.unwrap_or_default())
                    .map(|f| self.absolute(Path::new(f)))
                    .collect();
                tool.file = tool.changed.first().cloned();
                // A patch to several files doesn't say here which hunk is whose.
                if tool.changed.len() == 1 {
                    tool.replaced = hunks(patch.unwrap_or_default());
                }
            }
            _ => {}
        }
        tool
    }

    fn absolute(&self, path: &Path) -> PathBuf {
        match self.meta.as_ref().and_then(|m| str_at(m, "cwd")) {
            Some(cwd) => Path::new(cwd).join(path),
            None => path.to_path_buf(),
        }
    }

    fn tool_at(&mut self, at: usize) -> Option<&mut ToolCall> {
        match self.events.get_mut(at) {
            Some(Event::Tool(tool)) => Some(tool),
            _ => None,
        }
    }

    /// The result the model saw.
    fn output(&mut self, at: usize, text: &str, ts: Option<DateTime<Utc>>) {
        let poll = self.polls.get(&at).cloned();
        let Some(tool) = self.tool_at(at) else {
            return;
        };
        tool.output_tokens = estimate_tokens(text);
        tool.ended = ts;
        match tool.kind {
            ToolKind::Shell | ToolKind::Read => {
                let result = Exec::parse(text);
                if let Some(session) = poll {
                    self.polled(&session, at, &result, ts);
                } else {
                    self.shell_done(at, result, ts);
                }
            }
            ToolKind::Edit if tool.outcome == Outcome::Unknown => {
                let exit = Exec::parse(text).and_then(|r| r.exit);
                let outcome = if exit == Some(0) || text.starts_with("Success") {
                    Outcome::Ok
                } else if exit.is_none() && refused(text) {
                    Outcome::Rejected
                } else {
                    Outcome::Failed
                };
                edited(tool, outcome, text);
            }
            _ => {}
        }
    }

    /// What a command's result says. `None`: a message in its place, because it never ran.
    fn shell_done(&mut self, at: usize, result: Option<Exec>, ts: Option<DateTime<Utc>>) {
        let folder = self
            .folders
            .get(&at)
            .map_or(Path::new(""), PathBuf::as_path);
        let folder = self.absolute(folder);
        if result.as_ref().is_some_and(|r| r.cut) {
            self.cut.insert(at);
        }
        let cut = self.cut.contains(&at);
        let Some(tool) = self.tool_at(at) else {
            return;
        };
        let Some(result) = result else {
            // A patch typed in a shell line is applied by Codex, with a plain message.
            if tool.outcome == Outcome::Unknown {
                tool.outcome = Outcome::Rejected;
            }
            return;
        };
        if let (Some(ran), Some(ts)) = (result.wall, ts) {
            // Without the wait for the user's permission.
            tool.started = Some(ts - ran);
        }
        if let Some(session) = result.running {
            tool.background = true;
            self.running.insert(session, at);
            return;
        }
        exited(tool, result.exit, &result.output);
        let shown = tool.command.as_deref().and_then(command::file_read);
        (tool.kind, tool.file) = (ToolKind::Shell, None);
        if let (Outcome::Ok, false, Some((file, range))) = (tool.outcome, cut, shown) {
            tool.kind = ToolKind::Read;
            tool.file = Some(folder.join(file));
            tool.range = range;
            if range == LineRange::Whole {
                tool.total_lines = Some(result.output.lines().count() as u64);
            }
        }
    }

    /// A look at a command that was still running, from the `write_stdin` at `poll`.
    fn polled(
        &mut self,
        session: &str,
        poll: usize,
        result: &Option<Exec>,
        ts: Option<DateTime<Utc>>,
    ) {
        let Some(result) = result.as_ref().filter(|r| r.exit.is_some()) else {
            return;
        };
        let Some(at) = self.running.remove(session) else {
            return;
        };
        self.waited(at, poll);
        if let Some(tool) = self.tool_at(at) {
            tool.ended = ts;
            exited(tool, result.exit, &result.output);
        }
    }

    /// A command the model did nothing but wait for wasn't in the background.
    fn waited(&mut self, at: usize, until: usize) {
        let busy = self.events[at + 1..until]
            .iter()
            .any(|e| matches!(e, Event::Tool(t) if t.name != "write_stdin"));
        if let Some(tool) = self.tool_at(at) {
            tool.background = busy;
        }
    }

    fn event(&mut self, p: &Value, ts: Option<DateTime<Utc>>) {
        let call_id = str_at(p, "call_id");
        match str_at(p, "type").unwrap_or_default() {
            "token_count" => self.token_count(p.get("info").unwrap_or(&Value::Null)),
            "patch_apply_end" => self.changed(call_id, p, ts),
            "mcp_tool_call_end" => {
                let failure = p.get("result").and_then(|r| r.get("Err"));
                let call = p.get("invocation").unwrap_or(&Value::Null);
                self.mcp(call_id, call, p, failure.is_some(), failure, ts);
            }
            "task_complete" | "turn_complete" => {
                let error = p.pointer("/error/codex_error_info").and_then(Value::as_str);
                if error == Some("usage_limit_exceeded") {
                    self.open = None;
                    self.events.push(Event::LimitReached { ts });
                }
            }
            "item_completed" => {
                let item = p.get("item").unwrap_or(&Value::Null);
                let id = str_at(item, "id");
                match str_at(item, "type").unwrap_or_default() {
                    "CommandExecution" => self.command(id, item, ts),
                    "FileChange" => self.changed(id, item, ts),
                    "McpToolCall" => {
                        let failed = str_at(item, "status") == Some("failed");
                        self.mcp(id, item, item, failed, item.get("error"), ts);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// The tool an event is about. One that a script ran (`exec`, code mode) has no call of its
    /// own: the model saw the script's output, so this one has no size.
    fn known(&mut self, id: Option<&str>, tool: ToolCall, ts: Option<DateTime<Utc>>) -> usize {
        if let Some(&at) = id.and_then(|id| self.tools.get(id)) {
            return at;
        }
        let at = self.events.len();
        self.events.push(Event::Tool(ToolCall {
            started: ts,
            ended: ts,
            ..tool
        }));
        at
    }

    fn command(&mut self, id: Option<&str>, item: &Value, ts: Option<DateTime<Utc>>) {
        let source = str_at(item, "source").unwrap_or("agent");
        let status = str_at(item, "status").unwrap_or_default();
        // What the user typed, and each `write_stdin`, are items too.
        if matches!(source, "user_shell" | "unified_exec_interaction") || status == "in_progress" {
            return;
        }
        let mut tool = ToolCall::new("exec_command", ToolKind::Shell);
        tool.command = command_text(item.get("command"));
        let at = self.known(id, tool, ts);
        if let Some(folder) = str_at(item, "cwd") {
            let folder = folder.trim_start_matches("file://");
            self.folders.insert(at, folder.into());
        }
        let running = self.running.len();
        self.running.retain(|_, running| *running != at);
        if self.running.len() < running {
            self.waited(at, self.events.len());
        }
        let output = str_at(item, "aggregated_output").unwrap_or_default();
        if status == "declined" {
            if let Some(tool) = self.tool_at(at) {
                tool.outcome = Outcome::Rejected;
            }
            return;
        }
        if let Some(tool) = self.tool_at(at) {
            tool.ended = ts;
        }
        let result = Exec {
            exit: item.get("exit_code").and_then(Value::as_i64),
            wall: item.get("duration").and_then(duration),
            running: None,
            cut: false,
            output: output.to_owned(),
        };
        self.shell_done(at, Some(result), ts);
    }

    fn changed(&mut self, id: Option<&str>, p: &Value, ts: Option<DateTime<Utc>>) {
        let outcome = match str_at(p, "status") {
            Some("completed") => Outcome::Ok,
            Some("failed") => Outcome::Failed,
            Some("declined") => Outcome::Rejected,
            _ => match p.get("success").and_then(Value::as_bool) {
                Some(true) => Outcome::Ok,
                Some(false) => Outcome::Failed,
                None => Outcome::Unknown,
            },
        };
        let mut files: Vec<PathBuf> = p
            .get("changes")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .flat_map(|(path, change)| [Some(path.as_str()), str_at(change, "move_path")])
            .flatten()
            .map(|f| self.absolute(Path::new(f)))
            .collect();
        files.sort();
        let at = self.known(id, ToolCall::new("apply_patch", ToolKind::Edit), ts);
        if let Some(tool) = self.tool_at(at) {
            if tool.kind == ToolKind::Edit && tool.file.is_none() {
                tool.file = files.first().cloned();
            }
            tool.changed = files;
            edited(tool, outcome, str_at(p, "stderr").unwrap_or_default());
        }
    }

    fn mcp(
        &mut self,
        id: Option<&str>,
        call: &Value,
        p: &Value,
        failed: bool,
        error: Option<&Value>,
        ts: Option<DateTime<Utc>>,
    ) {
        let part = |key| str_at(call, key).unwrap_or("unknown");
        let name = format!("mcp__{}__{}", part("server"), part("tool"));
        let at = self.known(id, ToolCall::new(name.clone(), ToolKind::Mcp), ts);
        if let Some(tool) = self.tool_at(at) {
            tool.name = name;
            tool.kind = ToolKind::Mcp;
            tool.ended = ts;
            if let (Some(ts), Some(ran)) = (ts, p.get("duration").and_then(duration)) {
                tool.started = Some(ts - ran);
            }
            if failed {
                tool.outcome = Outcome::Failed;
                tool.error = error
                    .and_then(|e| e.as_str().or_else(|| str_at(e, "message")))
                    .map(str::to_owned);
            } else {
                tool.outcome = Outcome::Ok;
            }
        }
    }
}

/// OpenAI counts cached tokens in the input, and reasoning in the output.
fn tokens(u: &Value) -> Usage {
    let (read, write) = (
        u64_at(u, "cached_input_tokens"),
        u64_at(u, "cache_write_input_tokens"),
    );
    Usage {
        input: u64_at(u, "input_tokens").saturating_sub(read + write),
        output: u64_at(u, "output_tokens"),
        cache_read: read,
        cache_write: write,
        cache_write_1h: 0,
    }
}

/// `{"secs": 1, "nanos": 500000000}`.
fn duration(v: &Value) -> Option<Duration> {
    let secs = v.get("secs")?.as_u64()?;
    Some(Duration::milliseconds(
        (secs.saturating_mul(1000) + u64_at(v, "nanos") / 1_000_000)
            .try_into()
            .ok()?,
    ))
}

/// `["bash", "-lc", "cargo test"]` gives `cargo test`.
fn command_text(command: Option<&Value>) -> Option<String> {
    let Value::Array(words) = command? else {
        return command?.as_str().map(str::to_owned);
    };
    let words: Vec<&str> = words.iter().filter_map(Value::as_str).collect();
    Some(match words.as_slice() {
        [shell, flag, script] if shell.ends_with("sh") && flag.starts_with('-') => {
            (*script).to_owned()
        }
        _ => words.join(" "),
    })
}

/// The files a patch names.
fn patched(patch: &str) -> impl Iterator<Item = &str> {
    patch.lines().filter_map(|l| {
        ["Add File: ", "Update File: ", "Delete File: ", "Move to: "]
            .iter()
            .find_map(|h| l.strip_prefix("*** ")?.strip_prefix(h))
            .map(str::trim)
    })
}

/// What each hunk of a patch replaces, without the lines around it.
fn hunks(patch: &str) -> Vec<Replaced> {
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

fn refused(text: &str) -> bool {
    text.contains("rejected by user") || text.contains("aborted by user")
}

fn edited(tool: &mut ToolCall, outcome: Outcome, error: &str) {
    tool.outcome = outcome;
    if matches!(outcome, Outcome::Failed | Outcome::Rejected) {
        tool.changed.clear();
    }
    tool.error = (outcome == Outcome::Failed).then(|| error.to_owned());
}

fn exited(tool: &mut ToolCall, exit: Option<i64>, output: &str) {
    tool.outcome = match exit {
        Some(0) => Outcome::Ok,
        Some(_) => Outcome::Failed,
        None if refused(output) => Outcome::Rejected,
        None => Outcome::Unknown,
    };
    tool.error = (tool.outcome == Outcome::Failed).then(|| output.to_owned());
}

/// The result of a command, as Codex shows it to the model.
struct Exec {
    exit: Option<i64>,
    /// How long it ran.
    wall: Option<Duration>,
    /// The terminal session it still runs in.
    running: Option<String>,
    /// Part of the output was left out.
    cut: bool,
    output: String,
}

impl Exec {
    /// A few header lines, then `Output:`. The first versions wrote JSON.
    fn parse(text: &str) -> Option<Exec> {
        let mut out = Exec {
            exit: None,
            wall: None,
            running: None,
            cut: text.contains("tokens truncated…")
                || text.contains("chars truncated…")
                || text.contains("[... omitted "),
            output: String::new(),
        };
        let seconds = |n: f64| Duration::milliseconds((n * 1000.0) as i64);
        if let Ok(Value::Object(json)) = serde_json::from_str::<Value>(text) {
            let meta = json.get("metadata")?;
            out.exit = meta.get("exit_code").and_then(Value::as_i64);
            out.wall = meta
                .get("duration_seconds")
                .and_then(Value::as_f64)
                .map(seconds);
            out.output = json.get("output")?.as_str()?.to_owned();
            return Some(out);
        }
        let mut rest = text;
        let mut known = false;
        while !rest.is_empty() {
            let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
            if line == "Output:" {
                rest = after;
                break;
            }
            if let Some(code) = line
                .strip_prefix("Exit code: ")
                .or_else(|| line.strip_prefix("Process exited with code "))
            {
                out.exit = code.trim().parse().ok();
            } else if let Some(time) = line.strip_prefix("Wall time: ") {
                let n = time.split(' ').next().and_then(|n| n.parse().ok());
                out.wall = n.map(seconds);
            } else if let Some(id) = line.strip_prefix("Process running with session ID ") {
                out.running = Some(id.trim().to_owned());
            } else if line.starts_with("Total output lines: ") {
                out.cut = true;
            } else if !line.starts_with("Chunk ID: ") && !line.starts_with("Original token count: ")
            {
                break;
            }
            known = true;
            rest = after;
        }
        out.output = rest.to_owned();
        known.then_some(out)
    }
}
