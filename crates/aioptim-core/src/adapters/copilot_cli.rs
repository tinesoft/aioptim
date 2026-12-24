//! Copilot CLI (`cpc`): one folder per session in `~/.copilot/session-state`, with a log of events
//! in `events.jsonl`. A long log moves to `events.<n>.jsonl`, and a new one goes on from there.
//! Copilot's app, and VS Code when it runs the CLI, write here too.
//!
//! See `.scratch/aioptim/research/harness-store-copilot-cli.md`. The events are in the schema that
//! comes with the CLI. The index in `session-store.db` is never read.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::common::{entries, hunks, parse_ts, patched, records, str_at, u64_at};
use super::events::Events;
use super::{Adapter, ReadFile, StoreFile};
use crate::model::{
    AddOn, AddOnKind, Call, Event, HarnessId, LineRange, Outcome, Session, ToolCall, ToolKind,
    Usage,
};
use crate::Env;

type Time = Option<DateTime<Utc>>;

pub(crate) struct CopilotCli;

const LOG: &str = "events.jsonl";

impl Adapter for CopilotCli {
    fn harness(&self) -> HarnessId {
        HarnessId::Cpc
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        let home = env.home();
        let folder = |var: &str, or: &str| env.var(var).map_or(home.join(or), PathBuf::from);
        let mut roots = vec![folder("COPILOT_HOME", ".copilot")];
        if env.var("COPILOT_HOME").is_none() {
            // Older versions, until a newer one moves their files.
            roots.push(folder("XDG_STATE_HOME", ".local/state").join(".copilot"));
            roots.push(folder("XDG_CONFIG_HOME", ".config").join(".copilot"));
        }
        roots.iter().map(|r| r.join("session-state")).collect()
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        let stores = self.stores(env);
        let folders = stores.iter().flat_map(|store| entries(store));
        folders
            .filter(|folder| folder.join(LOG).is_file())
            .map(|folder| {
                let mut beside = vec![folder.join("workspace.yaml")];
                beside.extend(archives(&folder));
                StoreFile::file(folder.join(LOG)).with(beside)
            })
            .collect()
    }

    fn read(&self, file: &StoreFile, _: &Path, _: Option<&HashSet<&str>>) -> ReadFile {
        let folder = file.path.parent().unwrap_or(&file.path);
        let archives = archives(folder);
        let mut out = ReadFile::default();
        let mut log = Log::default();
        for path in archives.iter().chain([&file.path]) {
            let text = match fs::read(path) {
                Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                Err(e) => return ReadFile::unreadable(path, e.to_string()),
            };
            out.warnings.extend(records(&text, |event| {
                // A new log repeats what it needs of the one before.
                let copy = event.get("checkpoint").and_then(Value::as_bool) == Some(true);
                if !copy || archives.is_empty() {
                    log.event(event);
                }
            }));
        }
        let about = fs::read_to_string(folder.join("workspace.yaml")).unwrap_or_default();
        if let Some(id) = folder.file_name() {
            out.sessions = log.finish(&id.to_string_lossy(), &about);
        }
        out
    }
}

/// `events.<n>.jsonl`, the oldest first.
fn archives(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<(u64, PathBuf)> = entries(folder)
        .into_iter()
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?;
            let n = name.strip_prefix("events.")?.strip_suffix(".jsonl")?;
            Some((n.parse().ok()?, path))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, path)| path).collect()
}

/// A value at the top of a YAML file: these are all plain or quoted on one line.
fn yaml<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let value = text
        .lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))?;
    let value = value.trim().trim_matches(['"', '\'']);
    (!matches!(value, "" | "null" | "~" | "|" | "|-" | ">" | ">-")).then_some(value)
}

#[derive(Default)]
struct Log {
    main: Draft,
    /// Every subagent writes in the log of its session, with its own id.
    subagents: BTreeMap<String, Draft>,
    /// The tool that started a subagent, and the kind of subagent.
    started: Vec<(String, String)>,
    /// The folder the session began in, and the one it is in now.
    project: Option<PathBuf>,
    cwd: Option<PathBuf>,
    model: String,
    used: Vec<AddOn>,
    /// Tools the user ran.
    by_user: HashSet<String>,
    /// When the user was asked for permission, by request.
    asked: HashMap<String, (Option<String>, Time)>,
    /// What each call used, by the id of its response. The record comes before the message.
    usage: BTreeMap<String, (String, Usage)>,
    /// Tokens of calls without a message, such as the one for a title.
    rest: Vec<(String, Usage)>,
    recorded: bool,
    shutdown: Shutdown,
}

/// A session as far as it is read: the user's, or a subagent's.
#[derive(Default)]
struct Draft {
    events: Events,
    /// The tool that started it.
    tool: Option<String>,
    model: String,
    /// The response its last call is from: one can be split into several messages.
    response: Option<String>,
}

/// The sums a session writes for each model when it ends. After a resume they go on, and a lower one
/// began again at zero.
#[derive(Default)]
struct Shutdown {
    last: BTreeMap<String, Usage>,
    sum: BTreeMap<String, Usage>,
}

impl Shutdown {
    fn add(&mut self, metrics: &Value) {
        for (model, metrics) in metrics.as_object().into_iter().flatten() {
            let now = usage(metrics.get("usage").unwrap_or(&Value::Null));
            let last = self.last.insert(model.clone(), now).unwrap_or_default();
            let from = match now.context() < last.context() {
                true => Usage::default(),
                false => last,
            };
            let sum = self.sum.entry(model.clone()).or_default();
            sum.input += now.input.saturating_sub(from.input);
            sum.output += now.output.saturating_sub(from.output);
            sum.cache_read += now.cache_read.saturating_sub(from.cache_read);
            sum.cache_write += now.cache_write.saturating_sub(from.cache_write);
        }
    }
}

/// The input has the cached tokens in it.
fn usage(u: &Value) -> Usage {
    let (cache_read, cache_write) = (u64_at(u, "cacheReadTokens"), u64_at(u, "cacheWriteTokens"));
    Usage {
        input: u64_at(u, "inputTokens").saturating_sub(cache_read + cache_write),
        output: u64_at(u, "outputTokens"),
        cache_read,
        cache_write,
        ..Usage::default()
    }
}

/// `claude-opus-4.6` is `claude-opus-4-6` to its maker.
fn model(name: &str) -> String {
    match name.starts_with("claude-") {
        true => name.replace('.', "-"),
        false => name.to_owned(),
    }
}

fn is(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool) == Some(true)
}

impl Log {
    fn event(&mut self, event: &Value) {
        // A copied event also has the time it was copied.
        let ts = str_at(event, "occurredAt").or(str_at(event, "timestamp"));
        let ts = ts.and_then(parse_ts);
        let none = Value::Null;
        let data = event.get("data").unwrap_or(&none);
        let kind = str_at(event, "type").unwrap_or_default();
        self.session_event(kind, data, ts);

        let draft = match str_at(event, "agentId") {
            None => &mut self.main,
            Some(id) => {
                let draft = self.subagents.entry(id.to_owned()).or_default();
                let parent = str_at(data, "parentToolCallId");
                draft.tool = draft.tool.take().or(parent.map(str::to_owned));
                draft
            }
        };
        draft.events.seen(ts);
        match kind {
            "user.message" => {
                let source = str_at(data, "source").filter(|s| !matches!(*s, "" | "user"));
                let typed = source.is_none()
                    && !is(data, "agentAuthored")
                    && !is(data, "isAutopilotContinuation")
                    // A command the user ran.
                    && str_at(data, "agentMode") != Some("shell");
                match str_at(data, "content") {
                    Some(text) if typed => draft.events.prompt(text, ts),
                    _ => draft.events.list.push(Event::Prompt { ts, text: None }),
                }
            }
            "assistant.message" => {
                if let Some(name) = str_at(data, "model") {
                    draft.model = model(name);
                }
                let id = str_at(data, "apiCallId").or(str_at(data, "messageId"));
                if id.is_none() || draft.response.as_deref() != id {
                    draft.response = id.map(str::to_owned);
                    let known = Some(&draft.model).filter(|m| !m.is_empty());
                    draft.events.call(Call {
                        id: id.map(|id| format!("cpc {id}")),
                        ts,
                        model: known.unwrap_or(&self.model).clone(),
                        usage: None,
                    });
                }
                let asked = data.get("toolRequests").and_then(Value::as_array);
                for request in asked.into_iter().flatten() {
                    let name = str_at(request, "name").unwrap_or("tool");
                    let mut tool = tool(name, request, self.cwd.as_deref());
                    tool.started = ts;
                    draft.events.ask(str_at(request, "toolCallId"), tool);
                }
            }
            "tool.execution_start" => {
                let Some(id) = str_at(data, "toolCallId") else {
                    return;
                };
                if draft.events.tool(id).is_none() {
                    // A program can run tools too: the model doesn't see their results.
                    if self.by_user.contains(id) || str_at(data, "programToolCallId").is_some() {
                        return;
                    }
                    let name = str_at(data, "toolName").unwrap_or("tool");
                    let tool = tool(name, data, self.cwd.as_deref());
                    draft.events.ask(Some(id), tool);
                }
                if let Some(tool) = draft.events.tool(id) {
                    tool.started = ts;
                }
            }
            "tool.execution_complete" => {
                let tool = str_at(data, "toolCallId").and_then(|id| draft.events.tool(id));
                if let Some(tool) = tool {
                    complete(tool, data, ts);
                }
            }
            "permission.requested" => {
                let request = data.get("permissionRequest").unwrap_or(&none);
                let tool = str_at(request, "toolCallId").map(str::to_owned);
                if let Some(id) = str_at(data, "requestId") {
                    self.asked.insert(id.to_owned(), (tool, ts));
                }
            }
            "permission.completed" => {
                let asked = str_at(data, "requestId").and_then(|id| self.asked.remove(id));
                let (tool, from) = asked.unwrap_or_default();
                let tool = tool.as_deref().or(str_at(data, "toolCallId"));
                let Some(tool) = tool.and_then(|id| draft.events.tool(id)) else {
                    return;
                };
                let answer = data.pointer("/result/kind").and_then(Value::as_str);
                if answer.is_some_and(|a| a.starts_with("denied") || a == "cancelled") {
                    tool.outcome = Outcome::Rejected;
                }
                if let (Some("human_response"), Some(from), Some(to)) =
                    (str_at(data, "decisionSource"), from, ts)
                {
                    let ms = (to - from).num_milliseconds().max(0) as u64;
                    tool.waited_ms = Some(tool.waited_ms.unwrap_or(0) + ms);
                    // It runs from here.
                    tool.started = Some(to);
                }
            }
            "session.compaction_complete" if is(data, "success") => draft.events.compaction(ts),
            "session.context_cleared" => draft.events.compaction(ts),
            "session.truncation" if u64_at(data, "messagesRemovedDuringTruncation") > 0 => {
                draft.events.compaction(ts)
            }
            "session.error"
                if matches!(str_at(data, "errorType"), Some("quota" | "rate_limit")) =>
            {
                draft.events.list.push(Event::LimitReached { ts })
            }
            _ => {}
        }
    }

    /// What an event says of the whole session.
    fn session_event(&mut self, kind: &str, data: &Value, ts: Time) {
        match kind {
            "session.start" | "session.resume" | "session.context_changed" => {
                let folder = str_at(data, "cwd");
                let folder = folder.or(data.pointer("/context/cwd").and_then(Value::as_str));
                if let Some(folder) = folder {
                    self.cwd = Some(folder.into());
                    self.project.get_or_insert(folder.into());
                }
                if let Some(name) = str_at(data, "selectedModel") {
                    self.model = model(name);
                }
                let began = str_at(data, "startTime").and_then(parse_ts);
                self.main.events.seen(began.or(ts));
            }
            "session.model_change" => {
                self.model = str_at(data, "newModel").map(model).unwrap_or_default();
            }
            "session.usage_record" => self.usage_record(data),
            // With records, the sums hold the same tokens again.
            "session.shutdown" if !self.recorded => {
                self.shutdown
                    .add(data.get("modelMetrics").unwrap_or(&Value::Null));
            }
            "subagent.started" => {
                let name = str_at(data, "agentName").unwrap_or_default();
                self.used.push(AddOn::new(AddOnKind::Subagent, name));
                if let Some(id) = str_at(data, "toolCallId") {
                    self.started.push((id.to_owned(), name.to_owned()));
                }
            }
            "skill.invoked" | "skill.invoked_ref" => {
                let name = str_at(data, "name");
                self.used
                    .extend(name.map(|n| AddOn::new(AddOnKind::Skill, n)));
            }
            "tool.user_requested" => {
                self.by_user
                    .extend(str_at(data, "toolCallId").map(str::to_owned));
            }
            "tool.execution_start" => {
                let server = str_at(data, "mcpConfigServerName").or(str_at(data, "mcpServerName"));
                self.used
                    .extend(server.map(|n| AddOn::new(AddOnKind::Mcp, n)));
            }
            _ => {}
        }
    }

    fn usage_record(&mut self, data: &Value) {
        self.recorded = true;
        let record = data.get("usage").unwrap_or(&Value::Null);
        let same = record
            .pointer("/accounting/usageId")
            .filter(|_| is(data, "apiCallIdFromUsageId"));
        let id = str_at(record, "apiCallId").or(same.and_then(Value::as_str));
        let name = str_at(record, "model").map(model).unwrap_or_default();
        let used = (name, usage(record));
        match id {
            Some(id) => {
                self.usage.insert(id.to_owned(), used);
            }
            None => self.rest.push(used),
        }
    }

    /// The session, and one for each subagent in it.
    fn finish(mut self, id: &str, about: &str) -> Vec<Session> {
        let project = self.project.take();
        let project = project.or_else(|| yaml(about, "cwd").map(PathBuf::from));
        for draft in [&mut self.main]
            .into_iter()
            .chain(self.subagents.values_mut())
        {
            for event in &mut draft.events.list {
                let Event::Call(call) = event else { continue };
                let own = call.id.as_deref().and_then(|id| id.strip_prefix("cpc "));
                if let Some((name, usage)) = own.and_then(|id| self.usage.remove(id)) {
                    call.usage = Some(usage);
                    if !name.is_empty() {
                        call.model = name;
                    }
                }
            }
        }
        let rest = self.rest.into_iter().chain(self.usage.into_values());
        for (model, usage) in rest.chain(
            self.shutdown
                .sum
                .into_iter()
                .map(|(name, usage)| (model(&name), usage)),
        ) {
            if usage != Usage::default() {
                self.main.events.list.push(Event::Total { model, usage });
            }
        }

        let mut out = vec![];
        for (own, mut draft) in self.subagents {
            // The log doesn't always say which tool started it.
            let tool = draft.tool.take().unwrap_or_else(|| own.clone());
            let at = self.started.iter().position(|(id, _)| *id == tool);
            let at = at.or((self.started.len() == 1).then_some(0));
            let (tool, kind) = at.map(|at| self.started.remove(at)).unzip();
            let returned = tool.and_then(|id| Some(self.main.events.tool(&id)?.output_tokens));
            let session = draft.events.session(
                HarnessId::Cpc,
                format!("{id}/{own}"),
                project.clone(),
                None,
                Some(id.to_owned()),
            );
            out.extend(session.map(|session| Session {
                subagent: kind,
                returned_tokens: returned,
                ..session
            }));
        }
        let title = yaml(about, "name").map(str::to_owned);
        let main = self
            .main
            .events
            .session(HarnessId::Cpc, id.to_owned(), project, title, None);
        let Some(main) = main else { return vec![] };
        out.insert(
            0,
            Session {
                used: Some(self.used),
                ..main
            },
        );
        out
    }
}

/// A tool from the message that asks for it, or from its start.
fn tool(name: &str, about: &Value, cwd: Option<&Path>) -> ToolCall {
    let none = Value::Null;
    let args = about.get("arguments").unwrap_or(&none);
    let kind = match (name, str_at(args, "command")) {
        _ if str_at(about, "mcpServerName").is_some() => ToolKind::Mcp,
        // The older tool for files.
        ("str_replace_editor", Some("view")) => ToolKind::Read,
        ("str_replace_editor", _) => ToolKind::Edit,
        ("view" | "read_file", _) => ToolKind::Read,
        ("edit" | "create" | "apply_patch", _) => ToolKind::Edit,
        ("grep" | "rg" | "glob", _) => ToolKind::Search,
        ("bash" | "powershell" | "local_shell", _) => ToolKind::Shell,
        ("task", _) => ToolKind::Subagent,
        _ => ToolKind::Other,
    };
    let mut tool = ToolCall::new(name, kind);
    tool.about(str_at(args, "path").or(str_at(args, "filePath")), cwd);
    tool.replaces(args);
    if name == "apply_patch" {
        let patch = args
            .as_str()
            .or(str_at(args, "input"))
            .or(str_at(args, "patch"));
        let patch = patch.unwrap_or_default();
        tool.replaced = hunks(patch);
        tool.changed = patched(patch)
            .map(|f| cwd.map_or_else(|| f.into(), |cwd| cwd.join(f)))
            .collect();
        tool.file = tool.changed.first().cloned();
    }
    if kind == ToolKind::Shell {
        tool.command = str_at(args, "command").map(str::to_owned);
        tool.background = str_at(args, "mode") == Some("async");
    }
    let range = args.get("view_range").and_then(Value::as_array);
    if let (ToolKind::Read, Some([from, to])) = (kind, range.map(Vec::as_slice)) {
        // -1 is the end of the file.
        let from = from.as_u64().unwrap_or(1);
        tool.range = LineRange::Lines(from, to.as_u64().unwrap_or(u64::MAX));
    }
    tool
}

fn complete(tool: &mut ToolCall, data: &Value, ts: Time) {
    let none = Value::Null;
    let error = data.get("error").unwrap_or(&none);
    let text = data.pointer("/result/content").and_then(Value::as_str);
    let text = text.or(str_at(error, "message")).unwrap_or_default();
    let (output, printed) = exited(text);
    let exit = data.pointer("/shellExecution/exitCode");
    let exit = exit.and_then(Value::as_i64).or(printed);
    let exit = exit.filter(|_| tool.kind == ToolKind::Shell);
    let refused = tool.outcome == Outcome::Rejected
        || matches!(str_at(error, "code"), Some("denied" | "rejected"));
    let failed = data.get("success").and_then(Value::as_bool) == Some(false);
    let outcome = match exit {
        _ if refused => Outcome::Rejected,
        _ if failed => Outcome::Failed,
        Some(code) if code != 0 => Outcome::Failed,
        _ => Outcome::Ok,
    };
    tool.answered(text, outcome, ts);
    if tool.error.is_some() {
        tool.error = Some(output.to_owned());
    }
    tool.found_nothing |=
        tool.kind == ToolKind::Search && text.starts_with("No files matched the pattern");
    if outcome != Outcome::Ok {
        tool.changed.clear();
    }
    let edits = data.get("fileEdits").and_then(Value::as_array);
    for file in edits
        .into_iter()
        .flatten()
        .filter_map(|e| str_at(e, "path"))
    {
        let file = PathBuf::from(file);
        if tool.kind == ToolKind::Edit {
            tool.file.get_or_insert_with(|| file.clone());
        }
        if tool.file.as_ref() != Some(&file) && !tool.changed.contains(&file) {
            tool.changed.push(file);
        }
    }
}

/// What a command printed, and the exit code in the last line: `<exited with exit code 1>`.
fn exited(text: &str) -> (&str, Option<i64>) {
    let last = text.trim_end().strip_suffix('>');
    match last.and_then(|t| t.rsplit_once("<exited with exit code ")) {
        Some((output, code)) => (output.trim_end(), code.parse().ok()),
        None => (text, None),
    }
}
