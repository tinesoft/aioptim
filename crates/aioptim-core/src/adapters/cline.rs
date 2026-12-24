//! Cline (`cln`): the sessions its CLI and newer extension keep in `~/.cline/data/sessions/`, and
//! the task folders of the older extension.
//!
//! See `.scratch/aioptim/research/harness-store-cline.md`. The list of sessions Cline keeps in a
//! database adds nothing to those files, so it is never opened.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use regex::Regex;
use serde_json::Value;

use super::common::{
    content_text, editor_storage, entries, first_line, hunks, parse_ts, patched, str_at, u64_at,
};
use super::tasks::{self, time, Tasks};
use super::{Adapter, AdapterWarning, ReadFile, StoreFile};
use crate::model::{
    estimate_tokens, AddOn, AddOnKind, Call, Event, HarnessId, LineRange, Outcome, Replaced,
    Session, SessionKey, ToolCall, ToolKind, Usage,
};
use crate::Env;

pub(crate) struct Cline;

static TASKS: Tasks = Tasks {
    harness: HarnessId::Cln,
    cache_in_input: false,
};

const MESSAGES: &str = ".messages.json";

fn data_root(env: &Env) -> PathBuf {
    env.var("CLINE_DATA_DIR").map_or_else(
        || {
            let root = env.var("CLINE_DIR").map(PathBuf::from);
            root.unwrap_or_else(|| env.home().join(".cline"))
                .join("data")
        },
        PathBuf::from,
    )
}

fn sessions_root(env: &Env) -> PathBuf {
    env.var("CLINE_SESSION_DATA_DIR")
        .map_or_else(|| data_root(env).join("sessions"), PathBuf::from)
}

/// The folders that can hold older tasks: the extension's in each editor, and Cline's own.
fn task_roots(env: &Env) -> Vec<PathBuf> {
    let extension = |storage: PathBuf| {
        ["saoudrizwan.claude-dev", "saoudrizwan.cline-nightly"].map(|id| storage.join(id))
    };
    let mut roots: Vec<PathBuf> = editor_storage(env)
        .into_iter()
        .flat_map(extension)
        .collect();
    roots.push(data_root(env));
    roots
}

impl Adapter for Cline {
    fn harness(&self) -> HarnessId {
        HarnessId::Cln
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        let tasks = task_roots(env).into_iter().map(|root| root.join("tasks"));
        [sessions_root(env)].into_iter().chain(tasks).collect()
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        let mut files: Vec<StoreFile> = entries(&sessions_root(env))
            .iter()
            .flat_map(|session| entries(session))
            .filter(|p| p.to_string_lossy().ends_with(MESSAGES))
            .map(StoreFile::file)
            .collect();
        // An editor and Cline's own folder can hold the same task.
        let mut tasks: HashMap<PathBuf, StoreFile> = HashMap::new();
        let changed = |f: &StoreFile| fs::metadata(&f.path).and_then(|m| m.modified()).ok();
        for file in task_roots(env).iter().flat_map(|r| tasks::discover(r)) {
            let id = file.path.parent().and_then(Path::file_name);
            let id = PathBuf::from(id.unwrap_or_default());
            match tasks.get(&id) {
                Some(other) if changed(other) >= changed(&file) => {}
                _ => {
                    tasks.insert(id, file);
                }
            }
        }
        let mut tasks: Vec<StoreFile> = tasks.into_values().collect();
        tasks.sort_by(|a, b| a.path.cmp(&b.path));
        files.extend(tasks);
        files
    }

    fn read(&self, file: &StoreFile, from: &Path, _only: Option<&HashSet<&str>>) -> ReadFile {
        if tasks::is_task(&file.path) {
            return TASKS.read(from);
        }
        let bytes = match fs::read(from) {
            Ok(bytes) => bytes,
            Err(e) => return ReadFile::unreadable(&file.path, e.to_string()),
        };
        let talk: Value = match serde_json::from_slice(&bytes) {
            Ok(talk) => talk,
            Err(e) => return ReadFile::unreadable(&file.path, e.to_string()),
        };
        match talk.get("messages").and_then(Value::as_array) {
            Some(messages) => ReadFile {
                sessions: session(&file.path, messages).into_iter().collect(),
                warnings: vec![],
            },
            None => ReadFile {
                sessions: vec![],
                warnings: vec![AdapterWarning::UnknownFormat {
                    what: "a session without messages".to_owned(),
                }],
            },
        }
    }
}

/// `sessions/<id>/<id>.messages.json`, or `<subagent>.messages.json` in the folder of its parent.
fn session(path: &Path, messages: &[Value]) -> Option<Session> {
    let folder = path.parent()?;
    let root = folder.file_name()?.to_string_lossy().into_owned();
    let name = path.file_name()?.to_string_lossy();
    let name = name.strip_suffix(MESSAGES)?;
    let manifest: Value = fs::read(folder.join(format!("{root}.json")))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let about = manifest.get("metadata").unwrap_or(&Value::Null);
    // Made from another harness's session, which that harness's own adapter reads.
    if about.get("importedFrom").is_some_and(|v| !v.is_null()) {
        return None;
    }
    let project = ["cwd", "workspace_root"]
        .iter()
        .find_map(|k| str_at(&manifest, k))
        .filter(|p| !p.is_empty())
        .map(PathBuf::from);
    let mut t = Transcript {
        folder: project.clone().unwrap_or_default(),
        model: str_at(&manifest, "model").unwrap_or_default().to_owned(),
        events: vec![],
        first_prompt: None,
        subagent: name != root,
        used: vec![],
        last_text: None,
        open: HashMap::new(),
    };
    for message in messages {
        t.message(message);
    }
    let times = || messages.iter().filter_map(|m| time(m.get("ts")));
    let own = name == root;
    let start = str_at(&manifest, "started_at").and_then(parse_ts);
    let started = start.filter(|_| own).or_else(|| times().min())?;
    let key = |id: String| SessionKey {
        harness: HarnessId::Cln,
        id,
    };
    Some(Session {
        key: key(match own {
            true => root.clone(),
            false => format!("{root}__{name}"),
        }),
        project,
        title: str_at(about, "title")
            .filter(|t| own && !t.is_empty())
            .map(str::to_owned)
            .or(t.first_prompt),
        started,
        updated: times().max().map_or(started, |last| last.max(started)),
        parent: (!own).then(|| key(root)),
        subagent: None,
        returned_tokens: t.last_text.filter(|_| !own),
        loaded: vec![],
        used: Some(t.used),
        events: t.events,
    })
}

/// What the user wrote, which Cline puts in `<user_input mode="act">`.
fn typed(text: &str) -> &str {
    let inner = text.split_once("<user_input").and_then(|(_, rest)| {
        let (_, rest) = rest.split_once('>')?;
        Some(rest.rsplit_once("</user_input>")?.0)
    });
    inner.unwrap_or(text).trim()
}

/// The tokens in `v`, which counts the cached ones in the input.
fn usage(v: &Value) -> Option<Usage> {
    let (read, write) = (u64_at(v, "cacheReadTokens"), u64_at(v, "cacheWriteTokens"));
    let usage = Usage {
        input: u64_at(v, "inputTokens").saturating_sub(read + write),
        output: u64_at(v, "outputTokens"),
        cache_read: read,
        cache_write: write,
        cache_write_1h: 0,
    };
    (usage != Usage::default()).then_some(usage)
}

struct Transcript {
    /// Where the relative paths of its tools start.
    folder: PathBuf,
    model: String,
    events: Vec<Event>,
    first_prompt: Option<String>,
    subagent: bool,
    used: Vec<AddOn>,
    /// Size of the last text the model wrote.
    last_text: Option<u64>,
    /// Tools without a result yet: the places in `events` of each file or command it asked for.
    open: HashMap<String, Vec<usize>>,
}

impl Transcript {
    fn message(&mut self, message: &Value) {
        let ts = time(message.get("ts"));
        let content = message.get("content").unwrap_or(&Value::Null);
        let about = message.get("metadata").unwrap_or(&Value::Null);
        let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
        if about.get("displayOnly") == Some(&true.into()) {
            return;
        }
        if str_at(message, "role") == Some("assistant") {
            if let Some(model) = message.pointer("/modelInfo/id").and_then(Value::as_str) {
                self.model = model.to_owned();
            }
            self.call(message.get("metrics"), ts);
            for block in blocks {
                match str_at(block, "type") {
                    Some("tool_use") => self.ask(block, ts),
                    Some("text") => self.last_text = str_at(block, "text").map(estimate_tokens),
                    _ => {}
                }
            }
            return;
        }
        if str_at(about, "kind") == Some("compaction") {
            // It removed messages, and kept the sum of their tokens.
            if let Some(usage) = about.get("usageBefore").and_then(usage) {
                self.events.push(Event::Total {
                    model: self.model.clone(),
                    usage,
                });
            }
            self.events.push(Event::Compaction { ts });
        }
        let mut written = content.is_string();
        for block in blocks {
            match str_at(block, "type") {
                Some("tool_result") => self.result(block),
                Some("text" | "image" | "file") => written = true,
                _ => {}
            }
        }
        if written {
            let text = content_text(Some(content));
            let text = typed(&text);
            self.first_prompt = self.first_prompt.take().or_else(|| first_line(text));
            self.events.push(Event::Prompt {
                ts,
                text: (!self.subagent && !text.is_empty()).then(|| text.to_owned()),
            });
        }
    }

    fn call(&mut self, metrics: Option<&Value>, ts: Option<DateTime<Utc>>) {
        let usage = metrics.and_then(usage);
        // A fork copies messages with their time and tokens.
        let id = ts.zip(usage).map(|(ts, u)| {
            format!(
                "cln {} {} {} {} {}",
                ts.timestamp_millis(),
                u.input,
                u.output,
                u.cache_read,
                u.cache_write
            )
        });
        self.events.push(Event::Call(Call {
            id,
            ts,
            model: self.model.clone(),
            usage,
        }));
    }

    fn ask(&mut self, block: &Value, ts: Option<DateTime<Utc>>) {
        let name = str_at(block, "name").unwrap_or("tool");
        let input = block.get("input").unwrap_or(&Value::Null);
        if let Some((server, _)) = name.split_once("__") {
            self.used.push(AddOn::new(AddOnKind::Mcp, server));
        } else if name == "skills" {
            let skill = str_at(input, "skill");
            self.used
                .extend(skill.map(|s| AddOn::new(AddOnKind::Skill, s)));
        }
        let mut tool = ToolCall::new(name, kind(name));
        // When it was asked for. The time of its result can include the wait for the user to allow
        // it, so it isn't known how long it ran.
        tool.started = ts;
        let mut all = vec![];
        match tool.kind {
            ToolKind::Shell => {
                for command in list(input, &["commands", "command", "cmd"]) {
                    let mut one = tool.clone();
                    one.command = command_line(command);
                    all.push(one);
                }
            }
            ToolKind::Read => {
                for file in list(input, &["files", "file_paths", "paths"]) {
                    let mut one = tool.clone();
                    let path = ["path", "file_path", "filePath"];
                    let path = file
                        .as_str()
                        .or_else(|| path.iter().find_map(|k| str_at(file, k)));
                    one.file = path.map(|p| self.folder.join(p));
                    one.range = range(file);
                    all.push(one);
                }
            }
            ToolKind::Edit => {
                tool.file = str_at(input, "path").map(|p| self.folder.join(p));
                let patch = input.as_str().or_else(|| str_at(input, "input"));
                let patch = patch.unwrap_or_default();
                tool.changed = patched(patch).map(|f| self.folder.join(f)).collect();
                // A patch to several files doesn't say here which hunk is whose.
                if tool.changed.len() == 1 {
                    tool.replaced = hunks(patch);
                }
                let both = str_at(input, "old_text").zip(str_at(input, "new_text"));
                if let Some((old, new)) = both {
                    tool.replaced = vec![Replaced::new(old, new)];
                }
            }
            _ => {}
        }
        if all.is_empty() {
            all.push(tool);
        }
        let first = self.events.len();
        if let Some(id) = str_at(block, "id") {
            let places = (first..first + all.len()).collect();
            self.open.insert(id.to_owned(), places);
        }
        self.events.extend(all.into_iter().map(Event::Tool));
    }

    fn result(&mut self, block: &Value) {
        let id = str_at(block, "tool_use_id").unwrap_or_default();
        let Some(places) = self.open.remove(id) else {
            return;
        };
        let content = block.get("content");
        let text = content_text(content);
        let failed = block.get("is_error") == Some(&true.into());
        let parsed: Value = serde_json::from_str(&text).unwrap_or_default();
        let parsed = match content {
            Some(v) if text.is_empty() => v,
            _ => &parsed,
        };
        let each = parsed.as_array().map(Vec::as_slice).unwrap_or_default();
        let result = |v: &Value| match v {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        if each.len() == places.len() && each.iter().all(|r| r.get("success").is_some()) {
            for (place, one) in places.into_iter().zip(each) {
                let text = result(one.get("result").unwrap_or(&Value::Null));
                let ok = one.get("success") == Some(&true.into());
                self.finish(place, &text, str_at(one, "error").filter(|_| !ok), !ok);
            }
            return;
        }
        // One result for everything: which part of it is whose isn't known.
        let one = places.len() == 1;
        let error = str_at(parsed, "error");
        for (n, place) in places.into_iter().enumerate() {
            let text = if n == 0 && error.is_none() {
                &*text
            } else {
                ""
            };
            self.finish(place, text, error, failed);
            if let (false, Some(Event::Tool(tool))) = (one, self.events.get_mut(place)) {
                tool.file = None;
            }
        }
    }

    fn finish(&mut self, place: usize, text: &str, error: Option<&str>, failed: bool) {
        static CUT: OnceLock<Regex> = OnceLock::new();
        let Some(Event::Tool(tool)) = self.events.get_mut(place) else {
            return;
        };
        let both = match error {
            Some(error) if text.is_empty() => error.to_owned(),
            Some(error) => format!("{text}\n{error}"),
            None => text.to_owned(),
        };
        tool.output_tokens = estimate_tokens(&both);
        tool.found_nothing =
            tool.kind == ToolKind::Search && !failed && text.starts_with("No results found");
        let refused = error.is_some_and(|e| {
            e.contains("NOT a tool or system failure")
                || e.ends_with("is disabled by policy")
                || e.ends_with("was blocked by a runtime hook")
        });
        tool.outcome = match failed {
            _ if refused => Outcome::Rejected,
            true => Outcome::Failed,
            false => Outcome::Ok,
        };
        if tool.outcome == Outcome::Failed {
            tool.error = Some(both);
        }
        if tool.outcome != Outcome::Ok {
            tool.changed.clear();
        }
        let cut = CUT.get_or_init(|| {
            Regex::new(r"\[Showing lines (\d+)-(\d+) of (\d+)").expect("a valid pattern")
        });
        if tool.kind == ToolKind::Read {
            if let Some(c) = cut.captures(text) {
                let number = |n: &str| n.parse().unwrap_or(1);
                tool.range = LineRange::Lines(number(&c[1]), number(&c[2]));
                tool.total_lines = c[3].parse().ok();
            }
        }
    }
}

/// What a tool was asked for. Models don't always follow its schema, and Cline accepts a list, one
/// thing alone, or the same without the name around it.
fn list<'a>(input: &'a Value, names: &[&str]) -> Vec<&'a Value> {
    match names.iter().find_map(|n| input.get(*n)) {
        // `{command, args}` is one command.
        Some(Value::String(_)) if input.get("args").is_some() => vec![input],
        Some(Value::Array(all)) => all.iter().collect(),
        Some(one) => vec![one],
        None => match input {
            Value::Array(all) => all.iter().collect(),
            Value::Null => vec![],
            one => vec![one],
        },
    }
}

fn command_line(command: &Value) -> Option<String> {
    if let Some(line) = command.as_str() {
        return Some(line.to_owned());
    }
    let args = command.get("args").and_then(Value::as_array);
    let args = args.into_iter().flatten().filter_map(Value::as_str);
    let words: Vec<&str> = [str_at(command, "command")?]
        .into_iter()
        .chain(args)
        .collect();
    Some(words.join(" "))
}

fn range(file: &Value) -> LineRange {
    let number = |key: &str| file.get(key).and_then(Value::as_u64);
    match (number("start_line"), number("end_line")) {
        (None | Some(0 | 1), None) => LineRange::Whole,
        (from, to) => LineRange::Lines(from.unwrap_or(1), to.unwrap_or(u64::MAX)),
    }
}

fn kind(name: &str) -> ToolKind {
    match name {
        "read_files" => ToolKind::Read,
        "search_codebase" => ToolKind::Search,
        "editor" | "apply_patch" => ToolKind::Edit,
        "run_commands" => ToolKind::Shell,
        "spawn_agent" => ToolKind::Subagent,
        _ if name.contains("__") => ToolKind::Mcp,
        _ => ToolKind::Other,
    }
}
