//! Grok Build (`grk`): one folder per session, in `~/.grok/sessions/<project>/`.
//!
//! See `.scratch/aioptim/research/harness-store-grok-build.md`. `updates.jsonl` is what happened,
//! `events.jsonl` how long each tool took, and `usage.json` the tokens of each turn. Those include
//! what the turn's subagents used, so a subagent session has none of its own.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use serde_json::Value;

use super::common::{content_text, entries, hunks, parse_ts, patched, records, str_at, u64_at};
use super::events::Events;
use super::{Adapter, ReadFile, StoreFile};
use crate::model::{
    Call, Event, HarnessId, LineRange, Outcome, Session, ToolCall, ToolKind, Usage,
};
use crate::Env;

pub(crate) struct GrokBuild;

const UPDATES: &str = "updates.jsonl";
const SUMMARY: &str = "summary.json";
const USAGE: &str = "usage.json";
const EVENTS: &str = "events.jsonl";

impl Adapter for GrokBuild {
    fn harness(&self) -> HarnessId {
        HarnessId::Grk
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        let root = env.var("GROK_HOME").map(PathBuf::from);
        let root = root.unwrap_or_else(|| env.home().join(".grok"));
        vec![root.join("sessions")]
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        let projects = self.stores(env).into_iter().flat_map(|root| entries(&root));
        projects
            .flat_map(|project| entries(&project))
            .filter(|session| session.join(UPDATES).is_file())
            .map(|session| {
                let beside = [SUMMARY, USAGE, EVENTS].map(|name| session.join(name));
                StoreFile::file(session.join(UPDATES)).with(beside.into())
            })
            .collect()
    }

    fn read(&self, file: &StoreFile, _: &Path, _: Option<&HashSet<&str>>) -> ReadFile {
        let text = match fs::read_to_string(&file.path) {
            Ok(text) => text,
            Err(e) => return ReadFile::unreadable(&file.path, e.to_string()),
        };
        let dir = file.path.parent().unwrap_or(&file.path);
        let summary = json(&dir.join(SUMMARY));
        let mut reader = Reader::new(&summary);
        let mut out = ReadFile::default();
        out.warnings
            .extend(records(&text, |record| reader.update(record)));
        reader.say();
        let events = fs::read_to_string(dir.join(EVENTS)).unwrap_or_default();
        out.warnings
            .extend(records(&events, |event| reader.event(event)));
        reader.wait();
        let id = str_at(summary.get("info").unwrap_or(&Value::Null), "id");
        let id = id.map_or_else(
            || {
                let name = dir.file_name().unwrap_or_default();
                name.to_string_lossy().into_owned()
            },
            str::to_owned,
        );
        out.sessions
            .extend(reader.finish(id, &summary, &json(&dir.join(USAGE))));
        out
    }
}

/// What a JSON file beside a session holds. A session can be read without it.
fn json(path: &Path) -> Value {
    let bytes = fs::read(path).unwrap_or_default();
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// A model as its provider names it: Grok Build adds `-build` to some.
fn model(name: &str) -> String {
    let plain = name.strip_suffix("-build");
    let plain = plain.filter(|n| {
        let version = n.strip_prefix("grok-");
        version.is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
    });
    plain.unwrap_or(name).to_owned()
}

/// The input includes the cached tokens, and the output the reasoning.
fn usage(v: &Value) -> Usage {
    let (read, write) = (
        u64_at(v, "cachedReadTokens"),
        u64_at(v, "cacheCreationTokens"),
    );
    Usage {
        input: u64_at(v, "inputTokens").saturating_sub(read + write),
        output: u64_at(v, "outputTokens"),
        cache_read: read,
        cache_write: write,
        cache_write_1h: 0,
    }
}

/// The user's words so far, which can come in pieces that share an index.
struct Said {
    index: Option<u64>,
    text: String,
    ts: Option<DateTime<Utc>>,
}

/// The user allowed or refused a tool of this name.
struct Wait {
    tool: String,
    answered: DateTime<Utc>,
    ms: u64,
}

#[derive(Default)]
struct Reader {
    events: Events,
    cwd: Option<PathBuf>,
    model: String,
    /// A fork has the records of the session it left up to this time.
    forked: Option<DateTime<Utc>>,
    /// When the response being recorded began, which tells it from the next.
    stream: Option<i64>,
    said: Option<Said>,
    /// The tokens in the updates, for a session without a usage file.
    turns: Vec<Value>,
    /// The ids of the tools, in the order asked for.
    asked: Vec<String>,
    /// The name of each tool, by its id.
    names: HashMap<String, String>,
    waits: Vec<Wait>,
}

impl Reader {
    fn new(summary: &Value) -> Self {
        let info = summary.get("info").unwrap_or(&Value::Null);
        // A worktree's session belongs to the project it was made from.
        let cwd = str_at(summary, "source_workspace_dir")
            .or(str_at(summary, "prompt_display_cwd"))
            .or(str_at(info, "cwd"));
        Reader {
            cwd: cwd.map(PathBuf::from),
            model: model(str_at(summary, "current_model_id").unwrap_or_default()),
            forked: str_at(summary, "forked_at").and_then(parse_ts),
            ..Reader::default()
        }
    }

    fn copied(&self, ts: Option<DateTime<Utc>>) -> bool {
        self.forked.zip(ts).is_some_and(|(forked, ts)| ts <= forked)
    }

    /// Records what the user said, once it is whole.
    fn say(&mut self) {
        if let Some(said) = self.said.take() {
            if !said.text.trim_start().starts_with("<system-reminder>") {
                self.events.prompt(&said.text, said.ts);
            }
        }
    }

    /// Goes on with the call being recorded, or starts another.
    fn call(&mut self, stream: Option<i64>, ts: Option<DateTime<Utc>>) {
        let same = stream.is_none() || stream == self.stream;
        self.stream = stream;
        if !same || self.events.open_call().is_none() {
            self.events.call(Call {
                ts,
                model: self.model.clone(),
                ..Call::default()
            });
        }
    }

    /// One line of `updates.jsonl`.
    fn update(&mut self, record: &Value) {
        let null = Value::Null;
        let params = record.get("params").unwrap_or(&null);
        let update = params.get("update").unwrap_or(&null);
        let meta = params.get("_meta").unwrap_or(&null);
        let number = |v: &Value, key: &str| v.get(key).and_then(Value::as_i64);
        let ts = number(meta, "agentTimestampMs")
            .and_then(DateTime::from_timestamp_millis)
            .or_else(|| DateTime::from_timestamp(number(record, "timestamp")?, 0));
        if self.copied(ts) {
            return;
        }
        self.events.seen(ts);
        let kind = str_at(update, "sessionUpdate").unwrap_or_default();
        if kind != "user_message_chunk" {
            self.say();
        }
        let stream = number(meta, "streamStartMs");
        match kind {
            "user_message_chunk" => {
                let about = update.get("_meta").unwrap_or(&null);
                if let Some(name) = str_at(about, "modelId") {
                    self.model = model(name);
                }
                let text = update.pointer("/content/text").and_then(Value::as_str);
                let text = text.unwrap_or_default();
                let index = about.get("promptIndex").and_then(Value::as_u64);
                match &mut self.said {
                    Some(said) if said.index == index => said.text.push_str(text),
                    _ => {
                        self.say();
                        if !own_prompt(str_at(meta, "promptId").unwrap_or_default()) {
                            let text = text.to_owned();
                            self.said = Some(Said { index, text, ts });
                        }
                    }
                }
            }
            "agent_message_chunk" | "agent_thought_chunk" => self.call(stream, ts),
            "tool_call" => self.ask(update, stream, ts),
            "tool_call_update" => self.answer(update, ts),
            "model_changed" => {
                self.model = model(str_at(update, "model_id").unwrap_or_default());
            }
            "auto_compact_completed" | "compaction_checkpoint" => self.events.compaction(ts),
            "turn_completed" => self.turns.extend(update.get("usage").cloned()),
            _ => {}
        }
    }

    fn ask(&mut self, update: &Value, stream: Option<i64>, ts: Option<DateTime<Utc>>) {
        let id = str_at(update, "toolCallId").unwrap_or_default();
        // The user ran it, with `!`.
        if id.starts_with("bash-mode-") || self.names.contains_key(id) {
            return;
        }
        self.call(stream, ts);
        let name = str_at(update, "title").unwrap_or("tool");
        let input = update.get("rawInput").unwrap_or(&Value::Null);
        let mut tool = tool(name, input, self.cwd.as_deref());
        // Until `events.jsonl` says when it ran.
        tool.started = ts;
        self.events.ask(Some(id), tool);
        self.asked.push(id.to_owned());
        self.names.insert(id.to_owned(), name.to_owned());
    }

    fn answer(&mut self, update: &Value, ts: Option<DateTime<Utc>>) {
        let id = str_at(update, "toolCallId").unwrap_or_default();
        let (Some(name), Some(call)) = (self.names.get(id), self.events.tool(id)) else {
            return;
        };
        // The input is whole only here when the model was still writing it.
        if let Some(input) = update.get("rawInput").filter(|i| i.is_object()) {
            let started = call.started;
            *call = tool(name, input, self.cwd.as_deref());
            call.started = started;
        }
        let ok = match str_at(update, "status") {
            Some("completed") => true,
            Some("failed") => false,
            _ => return,
        };
        let result = result(update.get("rawOutput").unwrap_or(&Value::Null), ok);
        let text = result.text.unwrap_or_else(|| {
            let content = update.get("content").and_then(Value::as_array);
            let blocks = content.into_iter().flatten();
            let blocks = blocks.filter_map(|b| b.get("content")).cloned().collect();
            content_text(Some(&Value::Array(blocks)))
        });
        let outcome = if result.ok {
            Outcome::Ok
        } else {
            Outcome::Failed
        };
        call.answered(&text, outcome, None);
        call.found_nothing |= call.kind == ToolKind::Search && result.nothing;
        call.background |= result.background;
        // The time of a command can include the user's answer: `events.jsonl` knows better.
        if call.kind != ToolKind::Shell {
            call.ended = ts;
        }
        if call.kind == ToolKind::Read {
            call.total_lines = result.lines;
            // Grok's own limit cut the file.
            let cut = result.limit.zip(result.lines).filter(|(n, all)| n < all);
            if let (LineRange::Whole, Some((limit, _))) = (call.range, cut) {
                call.range = LineRange::Lines(1, limit);
            }
        }
    }

    /// One line of `events.jsonl`: how long a tool took, and the user before it.
    fn event(&mut self, event: &Value) {
        let ts = str_at(event, "ts").and_then(parse_ts);
        let Some(ts) = ts.filter(|ts| !self.copied(Some(*ts))) else {
            return;
        };
        match str_at(event, "type").unwrap_or_default() {
            "permission_resolved" => self.waits.push(Wait {
                tool: str_at(event, "tool_name").unwrap_or_default().to_owned(),
                answered: ts,
                ms: u64_at(event, "wait_ms"),
            }),
            "tool_completed" => {
                let id = str_at(event, "tool_call_id").unwrap_or_default();
                let Some(tool) = self.events.tool(id) else {
                    return;
                };
                let refused = [
                    "permission_rejected",
                    "permission_cancelled",
                    "hook_denied",
                    "cancelled",
                ];
                if str_at(event, "outcome").is_some_and(|o| refused.contains(&o)) {
                    (tool.outcome, tool.error) = (Outcome::Rejected, None);
                } else {
                    let ran = i64::try_from(u64_at(event, "duration_ms")).unwrap_or(0);
                    tool.started = Some(ts - Duration::milliseconds(ran));
                    tool.ended = Some(ts);
                }
            }
            _ => {}
        }
    }

    /// Gives each wait for permission to its tool. Grok asks for one at a time, in order, so it is
    /// the next of that name that hadn't ended when the user answered.
    fn wait(&mut self) {
        let mut next = 0;
        for wait in std::mem::take(&mut self.waits) {
            for (at, id) in self.asked.iter().enumerate().skip(next) {
                let named = self.names.get(id) == Some(&wait.tool);
                let Some(tool) = self.events.tool(id).filter(|_| named) else {
                    continue;
                };
                if tool.ended.is_none_or(|end| end >= wait.answered) {
                    tool.waited_ms = Some(wait.ms);
                    next = at + 1;
                    break;
                }
            }
        }
    }

    fn finish(mut self, id: String, summary: &Value, ledger: &Value) -> Option<Session> {
        let subagent = str_at(summary, "session_kind").is_some_and(|k| k.starts_with("subagent"));
        if !subagent {
            for (model, usage) in self.tokens(ledger) {
                self.events.list.push(Event::Total { model, usage });
            }
        }
        let title = ["generated_title", "session_summary"].iter();
        let mut title = title.filter_map(|k| str_at(summary, k));
        let title = title.find(|t| !t.is_empty()).map(str::to_owned);
        let parent = str_at(summary, "parent_session_id").filter(|_| subagent);
        let parent = parent.map(str::to_owned);
        let mut session = self
            .events
            .session(HarnessId::Grk, id, self.cwd, title, parent)?;
        let name = str_at(summary, "agent_name").filter(|_| subagent);
        session.subagent = name.map(str::to_owned);
        Some(session)
    }

    /// The tokens of each model, over all the turns.
    fn tokens(&self, ledger: &Value) -> BTreeMap<String, Usage> {
        let written = ledger.get("turns").and_then(Value::as_array);
        let mut sums: BTreeMap<String, Usage> = BTreeMap::new();
        for turn in written.unwrap_or(&self.turns) {
            // A fork starts with the turns of the session it left.
            if self.copied(str_at(turn, "endedAt").and_then(parse_ts)) {
                continue;
            }
            let each = turn.get("modelUsage").and_then(Value::as_object);
            let each: Vec<(&str, &Value)> = match each.filter(|m| !m.is_empty()) {
                Some(each) => each.iter().map(|(name, u)| (name.as_str(), u)).collect(),
                None => vec![(str_at(turn, "primaryModelId").unwrap_or(&self.model), turn)],
            };
            for (name, used) in each {
                let (sum, used) = (sums.entry(model(name)).or_default(), usage(used));
                sum.input += used.input;
                sum.output += used.output;
                sum.cache_read += used.cache_read;
                sum.cache_write += used.cache_write;
            }
        }
        sums.retain(|_, u| *u != Usage::default());
        sums
    }
}

/// Whether Grok wrote this prompt itself.
fn own_prompt(id: &str) -> bool {
    const OWN: [&str; 8] = [
        "task-completed-",
        "subagent-completed-",
        "parent-agent-message-",
        "parent-message-",
        "workflow-completed-",
        "notifications-",
        "goal-summary-",
        "goal-classifier-nudge-",
    ];
    OWN.iter().any(|own| id.starts_with(own))
}

/// What the output of a tool says.
#[derive(Default)]
struct Output {
    ok: bool,
    /// What the model saw, when the output has it.
    text: Option<String>,
    nothing: bool,
    background: bool,
    /// How many lines the file has, and how many the read gave at most.
    lines: Option<u64>,
    limit: Option<u64>,
}

/// Reads the output of a tool, whose shape depends on its `type`.
fn result(output: &Value, ok: bool) -> Output {
    let mut out = Output {
        ok,
        text: str_at(output, "message").map(str::to_owned),
        ..Output::default()
    };
    // The rest is under the name of what happened, such as `FileContent` or `FileNotFound`.
    let mut named = output.as_object().into_iter().flatten();
    let named = named.find(|(k, _)| *k != "type");
    let why = || named.map(|(_, v)| v.as_str().map_or_else(|| v.to_string(), str::to_owned));
    let happened = |what: &[&str]| what.iter().any(|k| output.get(*k).is_some());
    match str_at(output, "type").unwrap_or_default() {
        "Bash" => {
            out.text = str_at(output, "output_for_prompt").map(str::to_owned);
            out.background = str_at(output, "signal") == Some("backgrounded");
            let exit = output.get("exit_code").and_then(Value::as_i64);
            let late = output.get("timed_out") == Some(&true.into());
            out.ok &= out.background || (!late && exit.unwrap_or(0) == 0);
        }
        "BackgroundTaskStarted" => out.background = true,
        "ReadFile" => {
            if let Some(file) = output.get("FileContent") {
                out.text = str_at(file, "content").map(str::to_owned);
                out.lines = file.get("total_lines").and_then(Value::as_u64);
                out.limit = file.get("limit").and_then(Value::as_u64);
            } else if !happened(&["ImageContent", "PdfPageImages"]) {
                (out.ok, out.text) = (false, why());
            }
        }
        "SearchReplace" if !happened(&["EditsApplied"]) => {
            (out.ok, out.text) = (false, why());
        }
        "GrepSearch" => {
            out.nothing = output.get("match_count").and_then(Value::as_u64) == Some(0);
            // The message only says how many it found. The model saw the text, kept as bytes.
            let bytes = output.get("stdout").and_then(Value::as_array);
            let bytes = bytes.into_iter().flatten().filter_map(Value::as_u64);
            let bytes: Vec<u8> = bytes.filter_map(|b| u8::try_from(b).ok()).collect();
            out.text = Some(String::from_utf8_lossy(&bytes).into_owned());
        }
        _ => {}
    }
    out
}

fn kind(name: &str) -> ToolKind {
    match name {
        "read_file" | "read" => ToolKind::Read,
        "search_replace" | "edit" | "write" | "apply_patch" | "hashline_edit" => ToolKind::Edit,
        "run_terminal_command" | "run_terminal_cmd" | "bash" | "shell" => ToolKind::Shell,
        "grep" | "glob" | "list_dir" | "grep_files" => ToolKind::Search,
        "task" | "spawn_subagent" => ToolKind::Subagent,
        _ if name.starts_with("mcp__") => ToolKind::Mcp,
        _ => ToolKind::Other,
    }
}

fn tool(name: &str, input: &Value, cwd: Option<&Path>) -> ToolCall {
    // A tool of an MCP server is called through another.
    let through = str_at(input, "tool_name").filter(|t| name == "use_tool" && t.contains("__"));
    let name = through.map_or_else(|| name.to_owned(), |t| format!("mcp__{t}"));
    let mut tool = ToolCall::new(&*name, kind(&name));
    match tool.kind {
        ToolKind::Shell => {
            tool.command = str_at(input, "command").map(str::to_owned);
            tool.background = input.get("is_background") == Some(&true.into());
        }
        ToolKind::Read => {
            let number = |key: &str| input.get(key).and_then(Value::as_i64);
            let (from, count) = (number("offset"), number("limit"));
            // Counted from the end of the file, which lines those are isn't known.
            if from.is_none_or(|f| f >= 0) {
                tool.about(str_at(input, "target_file"), cwd);
            }
            if from.is_some_and(|f| f > 1) || count.is_some() {
                let from = from.unwrap_or(1).max(1).unsigned_abs();
                let to = count.map_or(u64::MAX, |n| from.saturating_add(n.unsigned_abs()) - 1);
                tool.range = LineRange::Lines(from, to);
            }
        }
        ToolKind::Edit => {
            tool.about(str_at(input, "file_path"), cwd);
            tool.replaces(input);
            if let Some(patch) = str_at(input, "patch") {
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
