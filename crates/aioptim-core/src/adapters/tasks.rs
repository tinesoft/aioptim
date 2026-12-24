//! The task folders of Cline before its CLI, and of the extensions made from it:
//! `tasks/<id>/ui_messages.json` has the tokens of each call, and `api_conversation_history.json`,
//! next to it, what was said and the tools.
//!
//! See `.scratch/aioptim/research/harness-store-cline.md` and `harness-store-kilo-code.md`.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use regex::Regex;
use serde_json::{json, Map, Value};

use super::common::{content_text, entries, first_line, hunks, patched, str_at, u64_at};
use super::{ReadFile, StoreFile};
use crate::model::{
    estimate_tokens, AddOn, AddOnKind, Call, Event, HarnessId, LineRange, Outcome, Replaced,
    Session, SessionKey, ToolCall, ToolKind, Usage,
};

const UI: &str = "ui_messages.json";
const HISTORY: &str = "api_conversation_history.json";

pub(super) struct Tasks {
    pub harness: HarnessId,
    /// Whether `tokensIn` counts the cached tokens too.
    pub cache_in_input: bool,
}

/// The tasks in `root`, the folder an extension keeps its data in.
pub(super) fn discover(root: &Path) -> Vec<StoreFile> {
    entries(&root.join("tasks"))
        .iter()
        .map(|task| task.join(UI))
        .filter(|ui| ui.is_file())
        .map(StoreFile::file)
        .collect()
}

pub(super) fn is_task(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n == UI)
}

pub(super) fn time(v: Option<&Value>) -> Option<DateTime<Utc>> {
    v.and_then(Value::as_f64)
        .and_then(|ms| DateTime::from_timestamp_millis(ms as i64))
}

/// What the interface logged, in its order.
enum Logged {
    /// A request to the model that was billed.
    Request(Option<DateTime<Utc>>, Usage),
    /// Tokens of several requests: a subagent's, or those of messages the user took back.
    Total(Option<DateTime<Utc>>, Usage),
    Compaction(Option<DateTime<Utc>>),
}

impl Logged {
    fn ts(&self) -> Option<DateTime<Utc>> {
        match self {
            Logged::Request(ts, _) | Logged::Total(ts, _) | Logged::Compaction(ts) => *ts,
        }
    }
}

impl Tasks {
    pub fn read(&self, ui: &Path) -> ReadFile {
        let load = |path: &Path| -> Result<Vec<Value>, ReadFile> {
            let fail = |why: String| ReadFile::unreadable(path, why);
            let bytes = fs::read(path).map_err(|e| fail(e.to_string()))?;
            serde_json::from_slice(&bytes).map_err(|e| fail(e.to_string()))
        };
        match (load(ui), load(&ui.with_file_name(HISTORY))) {
            (Ok(log), Ok(history)) => ReadFile {
                sessions: self.session(ui, &log, &history).into_iter().collect(),
                warnings: vec![],
            },
            (Err(failed), _) | (_, Err(failed)) => failed,
        }
    }

    fn session(&self, ui: &Path, log: &[Value], history: &[Value]) -> Option<Session> {
        let task = ui.parent()?;
        let id = task.file_name()?.to_string_lossy().into_owned();
        let project = history
            .iter()
            .find_map(|m| project(&content_text(m.get("content"))))
            .or_else(|| listed_project(task.parent()?.parent()?, &id));
        let mut t = Transcript {
            code: self.harness.code(),
            folder: project.clone().unwrap_or_default(),
            log: log.iter().filter_map(|m| self.logged(m)).collect(),
            model: String::new(),
            events: vec![],
            first_prompt: None,
            used: vec![],
            open: vec![],
        };
        for message in history {
            t.message(message);
        }
        t.drain(None, |_| true);
        let times = || log.iter().filter_map(|m| time(m.get("ts")));
        let started = times().min()?;
        Some(Session {
            key: SessionKey {
                harness: self.harness,
                id,
            },
            project,
            title: t.first_prompt,
            started,
            updated: times().max()?,
            parent: None,
            subagent: None,
            returned_tokens: None,
            loaded: vec![],
            used: Some(t.used),
            events: t.events,
        })
    }

    fn logged(&self, message: &Value) -> Option<Logged> {
        let ts = time(message.get("ts"));
        let say = str_at(message, "say")?;
        if say == "condense_context" {
            // Written while it runs, then again when it is done.
            let done = message.get("partial") != Some(&true.into());
            return done.then_some(Logged::Compaction(ts));
        }
        if !matches!(
            say,
            "api_req_started" | "deleted_api_reqs" | "subagent_usage"
        ) {
            return None;
        }
        let info: Value = serde_json::from_str(str_at(message, "text")?).ok()?;
        let (read, write) = (u64_at(&info, "cacheReads"), u64_at(&info, "cacheWrites"));
        let input = u64_at(&info, "tokensIn");
        let usage = Usage {
            input: match self.cache_in_input {
                // An input smaller than the cache is from a version that left it out.
                true => input.checked_sub(read + write).unwrap_or(input),
                false => input,
            },
            output: u64_at(&info, "tokensOut"),
            cache_read: read,
            cache_write: write,
            cache_write_1h: 0,
        };
        (usage != Usage::default()).then_some(match say {
            "api_req_started" => Logged::Request(ts, usage),
            _ => Logged::Total(ts, usage),
        })
    }
}

/// The folder the harness tells the model it works in.
fn project(text: &str) -> Option<PathBuf> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?m)^# Current (?:Working|Workspace) Directory \((.+)\) Files$")
            .expect("a valid pattern")
    });
    let folder = &re.captures(text)?[1];
    // With several folders open it only gives the name of the first.
    (!folder.starts_with("Primary: ")).then(|| folder.into())
}

/// The folder in the harness's list of tasks.
fn listed_project(root: &Path, id: &str) -> Option<PathBuf> {
    let list = fs::read(root.join("state/taskHistory.json")).ok()?;
    let list: Vec<Value> = serde_json::from_slice(&list).ok()?;
    let task = list.iter().find(|t| str_at(t, "id") == Some(id))?;
    let folder = str_at(task, "cwdOnTaskInitialization")
        .or_else(|| str_at(task, "shadowGitConfigWorkTree"))?;
    (!folder.is_empty()).then(|| folder.into())
}

struct Transcript {
    code: &'static str,
    /// Where the relative paths of its tools start.
    folder: PathBuf,
    log: VecDeque<Logged>,
    model: String,
    events: Vec<Event>,
    first_prompt: Option<String>,
    used: Vec<AddOn>,
    /// Tools without a result yet: the id, when there is one, and the place in `events`.
    open: Vec<(Option<String>, usize)>,
}

impl Transcript {
    /// Adds what was logged up to `until`, while `take` accepts it. `true` when it added a call.
    fn drain(&mut self, until: Option<DateTime<Utc>>, take: impl Fn(&Logged) -> bool) -> bool {
        let mut called = false;
        while let Some(next) = self.log.front() {
            let late = matches!((next.ts(), until), (Some(ts), Some(until)) if ts > until);
            if late || !take(next) {
                break;
            }
            match self.log.pop_front() {
                Some(Logged::Request(ts, usage)) => {
                    called = true;
                    // The harness gives a response no id that every version keeps.
                    let id = ts.map(|ts| {
                        format!(
                            "{} {} {} {} {} {}",
                            self.code,
                            ts.timestamp_millis(),
                            usage.input,
                            usage.output,
                            usage.cache_read,
                            usage.cache_write
                        )
                    });
                    self.events.push(Event::Call(Call {
                        id,
                        ts,
                        model: self.model.clone(),
                        usage: Some(usage),
                    }));
                }
                Some(Logged::Total(_, usage)) => self.events.push(Event::Total {
                    model: self.model.clone(),
                    usage,
                }),
                Some(Logged::Compaction(ts)) => self.events.push(Event::Compaction { ts }),
                None => {}
            }
        }
        called
    }

    fn message(&mut self, message: &Value) {
        let ts = time(message.get("ts"));
        let content = message.get("content").unwrap_or(&Value::Null);
        let text = content_text(Some(content));
        if str_at(message, "role") == Some("assistant") {
            if message.get("isSummary") != Some(&true.into()) {
                self.assistant(message, content, &text, ts);
            }
            return;
        }
        // The request that sends this message is logged before it.
        if ts.is_some() {
            self.drain(ts, |l| !matches!(l, Logged::Request(..)));
        }
        if let Some(model) = tag(&text, "model") {
            self.model = model.trim().to_owned();
        }
        self.results(content);
        for name in ["task", "user_message", "feedback"] {
            if let Some(written) = tag(&text, name) {
                self.first_prompt = self.first_prompt.take().or_else(|| first_line(written));
                self.events.push(Event::Prompt {
                    ts,
                    text: Some(written.trim().to_owned()),
                });
                break;
            }
        }
    }

    fn assistant(
        &mut self,
        message: &Value,
        content: &Value,
        text: &str,
        ts: Option<DateTime<Utc>>,
    ) {
        if let Some(model) = message
            .pointer("/modelInfo/modelId")
            .and_then(Value::as_str)
        {
            self.model = model.to_owned();
        }
        let called = match ts {
            Some(_) => self.drain(ts, |_| true),
            // Without times, each answer goes with the next request.
            None => {
                self.drain(None, |l| !matches!(l, Logged::Request(..)));
                let first = self.log.front().and_then(Logged::ts);
                first.is_some() && self.drain(first, |_| true)
            }
        };
        match self.events.last_mut() {
            Some(Event::Call(call)) if called => call.ts = ts.or(call.ts),
            _ if called => {}
            _ => self.events.push(Event::Call(Call {
                id: None,
                ts,
                model: self.model.clone(),
                usage: None,
            })),
        }
        self.open.clear();
        let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
        let native: Vec<&Value> = blocks
            .iter()
            .filter(|b| str_at(b, "type") == Some("tool_use"))
            .collect();
        if native.is_empty() {
            if let Some((name, input)) = xml_tool(text) {
                self.ask(None, name, &input, ts);
            }
        }
        for tool in native {
            let name = str_at(tool, "name").unwrap_or("tool");
            let input = tool.get("input").unwrap_or(&Value::Null);
            self.ask(str_at(tool, "id"), name, input, ts);
        }
    }

    fn ask(&mut self, id: Option<&str>, name: &str, input: &Value, ts: Option<DateTime<Utc>>) {
        if matches!(name, "condense" | "summarize_task") {
            self.events.push(Event::Compaction { ts });
            return;
        }
        self.used.extend(used(name, input));
        let mut tool = ToolCall::new(name, kind(name));
        // When it was asked for. When it ended isn't recorded, nor how long the user took to allow it.
        tool.started = ts;
        match tool.kind {
            ToolKind::Shell => tool.command = str_at(input, "command").map(str::to_owned),
            ToolKind::Read => {
                if let Some((file, range)) = target(input) {
                    tool.file = Some(self.folder.join(file));
                    tool.range = range;
                }
            }
            ToolKind::Edit => {
                let file = ["path", "file_path", "target_file", "absolutePath"]
                    .iter()
                    .find_map(|k| str_at(input, k));
                tool.file = file.map(|f| self.folder.join(f));
                let patch = str_at(input, "patch").or_else(|| str_at(input, "input"));
                let patch = patch.unwrap_or_default();
                tool.changed = patched(patch).map(|f| self.folder.join(f)).collect();
                tool.replaced = match str_at(input, "diff") {
                    Some(diff) => search_blocks(diff),
                    // A patch to several files doesn't say here which hunk is whose.
                    None if tool.changed.len() == 1 => hunks(patch),
                    None => vec![],
                };
                let both = |old, new| Some((str_at(input, old)?, str_at(input, new)?));
                if let Some((old, new)) = both("old_string", "new_string") {
                    tool.replaced = vec![Replaced::new(old, new)];
                }
            }
            _ => {}
        }
        self.open.push((id.map(str::to_owned), self.events.len()));
        self.events.push(Event::Tool(tool));
    }

    /// The results in a user message, for the tools of the answer before it.
    fn results(&mut self, content: &Value) {
        let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
        for (n, block) in blocks.iter().enumerate() {
            let found = match str_at(block, "type") {
                Some("tool_result") => {
                    let id = str_at(block, "tool_use_id");
                    let place = self.open.iter().position(|(open, _)| open.as_deref() == id);
                    let text = content_text(block.get("content"));
                    let body = unheaded(&text).map_or(text.clone(), str::to_owned);
                    let failed = block.get("is_error") == Some(&true.into());
                    place.map(|place| (place, body, failed))
                }
                // A tool written as XML: a header, and then its result in the same block or the next.
                Some("text") => {
                    let text = str_at(block, "text").unwrap_or_default();
                    let body = unheaded(text).map(|body| match body.is_empty() {
                        true => blocks.get(n + 1).and_then(|b| str_at(b, "text")),
                        false => Some(body),
                    });
                    let place = self.open.iter().position(|(id, _)| id.is_none());
                    body.zip(place)
                        .map(|(body, place)| (place, body.unwrap_or_default().to_owned(), false))
                }
                _ => None,
            };
            if let Some((place, body, failed)) = found {
                let (_, event) = self.open.remove(place);
                if let Some(Event::Tool(tool)) = self.events.get_mut(event) {
                    finish(tool, &body, failed);
                }
            }
        }
    }
}

/// The text after a header such as `[read_file for 'a.rs'] Result:`.
fn unheaded(text: &str) -> Option<&str> {
    let line = text.lines().next()?;
    let end = line.find("] Result:").filter(|_| line.starts_with('['))? + "] Result:".len();
    Some(text[end..].trim_start_matches(['\r', '\n']))
}

/// What a result says about its tool.
fn finish(tool: &mut ToolCall, text: &str, failed: bool) {
    static RE: OnceLock<[Regex; 3]> = OnceLock::new();
    let [exit, cut, total] = RE.get_or_init(|| {
        [
            r"(?i)exit code:? (-?\d+)",
            r"\(Showing lines (\d+)-(\d+) of (\d+) total",
            r"Showing only (\d+) of (\d+) total lines",
        ]
        .map(|re| Regex::new(re).expect("a valid pattern"))
    });
    tool.output_tokens = estimate_tokens(text);
    let json: Value = serde_json::from_str(text).unwrap_or_default();
    // Only what the harness says: the output of a command can hold anything.
    let said = text.split("\nOutput:").next().unwrap_or_default();
    let status = said.lines().next().unwrap_or_default();
    let refused = status.starts_with("The user denied this operation")
        || status.contains("due to user rejecting a previous tool");
    tool.outcome = match str_at(&json, "status") {
        Some("denied") => Outcome::Rejected,
        _ if refused => Outcome::Rejected,
        Some("error") => Outcome::Failed,
        _ if failed || status.starts_with("The tool execution failed") => Outcome::Failed,
        _ if tool.kind != ToolKind::Shell => Outcome::Ok,
        _ if ["still running", "Running in background"]
            .iter()
            .any(|s| status.contains(s)) =>
        {
            tool.background = true;
            Outcome::Ok
        }
        _ if status.contains("timed out") => Outcome::Failed,
        _ => match exit.captures(said).map(|c| c[1] == *"0") {
            Some(true) => Outcome::Ok,
            Some(false) => Outcome::Failed,
            None => Outcome::Unknown,
        },
    };
    if tool.outcome == Outcome::Failed {
        let error = str_at(&json, "error").or_else(|| tag(text, "error"));
        tool.error = Some(error.unwrap_or(text).trim().to_owned());
    }
    if tool.outcome != Outcome::Ok {
        tool.changed.clear();
    }
    tool.found_nothing = tool.kind == ToolKind::Search
        && ["Found 0 results", "No results found", "No files found"]
            .iter()
            .any(|s| text.starts_with(s));
    if tool.kind == ToolKind::Read {
        let number = |n: &str| n.parse().unwrap_or(1);
        if let Some(c) = cut.captures(text) {
            tool.range = LineRange::Lines(number(&c[1]), number(&c[2]));
            tool.total_lines = c[3].parse().ok();
        } else if let (LineRange::Whole, Some(c)) = (tool.range, total.captures(text)) {
            tool.range = LineRange::Lines(1, number(&c[1]));
            tool.total_lines = c[2].parse().ok();
        }
    }
}

const TOOLS: &[(&str, ToolKind)] = &[
    ("read_file", ToolKind::Read),
    ("write_to_file", ToolKind::Edit),
    ("replace_in_file", ToolKind::Edit),
    ("new_rule", ToolKind::Edit),
    ("apply_diff", ToolKind::Edit),
    ("apply_patch", ToolKind::Edit),
    ("search_and_replace", ToolKind::Edit),
    ("search_replace", ToolKind::Edit),
    ("edit_file", ToolKind::Edit),
    ("fast_edit_file", ToolKind::Edit),
    ("insert_content", ToolKind::Edit),
    ("delete_file", ToolKind::Edit),
    ("execute_command", ToolKind::Shell),
    ("search_files", ToolKind::Search),
    ("list_files", ToolKind::Search),
    ("list_code_definition_names", ToolKind::Search),
    ("codebase_search", ToolKind::Search),
    ("use_mcp_tool", ToolKind::Mcp),
    ("access_mcp_resource", ToolKind::Mcp),
    ("new_task", ToolKind::Subagent),
    ("use_subagents", ToolKind::Subagent),
    ("condense", ToolKind::Other),
    ("summarize_task", ToolKind::Other),
    ("web_fetch", ToolKind::Other),
    ("web_search", ToolKind::Other),
    ("browser_action", ToolKind::Other),
    ("use_skill", ToolKind::Other),
];

fn kind(name: &str) -> ToolKind {
    match TOOLS.iter().find(|(known, _)| *known == name) {
        Some((_, kind)) => *kind,
        None if name.starts_with("mcp_") || name.contains("0mcp0") => ToolKind::Mcp,
        None => ToolKind::Other,
    }
}

/// The add-ons a tool uses.
fn used(name: &str, input: &Value) -> Vec<AddOn> {
    let (kind, name) = match name {
        "use_mcp_tool" | "access_mcp_resource" => (AddOnKind::Mcp, str_at(input, "server_name")),
        "use_skill" => (AddOnKind::Skill, str_at(input, "skill_name")),
        // `mcp_server_tool`, where both may hold more `_`. Every start may be the server: a server
        // must not look unused when it isn't.
        _ => {
            let tool = name.strip_prefix("mcp_").unwrap_or_default();
            let starts = tool.match_indices('_').map(|(at, _)| &tool[..at]);
            return starts.map(|s| AddOn::new(AddOnKind::Mcp, s)).collect();
        }
    };
    name.map(|n| AddOn::new(kind, n)).into_iter().collect()
}

/// What each block of a `SEARCH` and `REPLACE` diff replaces.
fn search_blocks(diff: &str) -> Vec<Replaced> {
    let mut out = vec![];
    let (mut old, mut new) = (vec![], vec![]);
    // Which side the lines are of: neither, the old text or the new one.
    let mut side = 0;
    for line in diff.lines() {
        let mark = |c: char| line.starts_with(&c.to_string().repeat(3));
        match line.trim_end() {
            l if (mark('<') || mark('-')) && l.trim_end_matches('>').ends_with(" SEARCH") => {
                side = 1
            }
            l if side == 1 && mark('=') && l.chars().all(|c| c == '=') => side = 2,
            l if side == 2 && (mark('>') || mark('+')) && l.ends_with(" REPLACE") => {
                out.push(Replaced::new(&old.join("\n"), &new.join("\n")));
                old.clear();
                new.clear();
                side = 0;
            }
            // Kilo Code puts where the text starts above it.
            l if side == 1 && (l.starts_with(":start_line:") || l == "-------") => old.clear(),
            _ if side == 1 => old.push(line),
            _ if side == 2 => new.push(line),
            _ => {}
        }
    }
    out
}

/// What is between `<name>` and `</name>`.
fn tag<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(&format!("<{name}>"))?;
    Some(rest.split_once(&format!("</{name}>"))?.0)
}

/// The first tool written as XML in an answer. The harness runs one for each answer.
fn xml_tool(text: &str) -> Option<(&'static str, Value)> {
    let (_, name) = TOOLS
        .iter()
        .filter_map(|(name, _)| Some((text.find(&format!("<{name}>"))?, *name)))
        .min()?;
    let body = tag(text, name)?;
    let mut input = Map::new();
    for key in [
        "path",
        "command",
        "start_line",
        "end_line",
        "file_path",
        "target_file",
        "diff",
        "old_string",
        "new_string",
        "server_name",
        "skill_name",
    ] {
        if let Some(value) = tag(body, key) {
            input.insert(key.to_owned(), value.trim().into());
        }
    }
    if let Some(args) = tag(body, "args") {
        let files: Vec<Value> = args
            .split("</file>")
            .filter_map(|file| {
                let path = tag(file, "path")?.trim();
                let lines: Vec<Value> = tag(file, "line_range")
                    .and_then(|r| r.trim().split_once('-'))
                    .map(|(from, to)| json!({"start": from, "end": to}))
                    .into_iter()
                    .collect();
                Some(json!({"path": path, "lineRanges": lines}))
            })
            .collect();
        input.insert("files".to_owned(), files.into());
    }
    Some((name, input.into()))
}

/// The file a read asked for and its lines; `None` for several files, which share one result.
fn target(input: &Value) -> Option<(&str, LineRange)> {
    let number = |v: &Value, key: &str| {
        let v = v.get(key)?;
        v.as_u64().or_else(|| v.as_str()?.trim().parse().ok())
    };
    let lines = |from: Option<u64>, to: Option<u64>| match (from, to) {
        (None | Some(0 | 1), None) => LineRange::Whole,
        (from, to) => LineRange::Lines(from.unwrap_or(1), to.unwrap_or(u64::MAX)),
    };
    let Some(files) = input.get("files").and_then(Value::as_array) else {
        let range = lines(number(input, "start_line"), number(input, "end_line"));
        return Some((str_at(input, "path")?, range));
    };
    let [file] = files.as_slice() else {
        return None;
    };
    let ranges = ["lineRanges", "line_ranges"]
        .iter()
        .find_map(|k| file.get(k)?.as_array());
    let range = match ranges.map(Vec::as_slice).unwrap_or_default() {
        [] => LineRange::Whole,
        // Several parts are known only by the first.
        [first, ..] => lines(number(first, "start"), number(first, "end")),
    };
    Some((str_at(file, "path")?, range))
}
