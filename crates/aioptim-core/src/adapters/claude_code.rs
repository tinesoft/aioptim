//! Claude Code (`cla`): JSONL transcripts under `$CLAUDE_CONFIG_DIR|~/.claude/projects/`.
//!
//! See `.scratch/aioptim/research/harness-store-claude-code.md` for the store layout. aigrep's
//! adapter keeps the text; this one keeps what a finding needs: tokens, tools, errors and times.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::{Adapter, AdapterWarning, ReadFile, StoreFile};
use crate::model::{
    estimate_tokens, Call, Event, HarnessId, LineRange, Outcome, Session, SessionKey, ToolCall,
    ToolKind, Usage,
};
use crate::Env;

pub(crate) struct ClaudeCode;

impl Adapter for ClaudeCode {
    fn harness(&self) -> HarnessId {
        HarnessId::Cla
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        let config = env
            .var("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| env.home().join(".claude"));
        vec![config.join("projects")]
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        let mut files = vec![];
        for store in self.stores(env) {
            for project in entries(&store).into_iter().filter(|p| p.is_dir()) {
                for entry in entries(&project) {
                    if entry.is_dir() {
                        files.extend(
                            entries(&entry.join("subagents"))
                                .into_iter()
                                .filter(|p| is_transcript(p)),
                        );
                    } else if is_transcript(&entry) {
                        files.push(entry);
                    }
                }
            }
        }
        files.into_iter().map(|path| StoreFile { path }).collect()
    }

    fn read(&self, file: &StoreFile) -> ReadFile {
        let mut out = ReadFile::default();
        let text = match fs::read(&file.path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) => {
                out.warnings.push(AdapterWarning::StoreUnreadable {
                    path: file.path.clone(),
                    why: e.to_string(),
                });
                return out;
            }
        };
        let parent = parent_transcript(&file.path);
        let mut t = Transcript {
            subagent: parent.is_some(),
            ..Transcript::default()
        };
        t.parse(&text);
        if t.bad_lines > 0 {
            out.warnings.push(AdapterWarning::ParseErrors {
                count: t.bad_lines,
                first: std::mem::take(&mut t.first_bad),
            });
        }
        // Metadata alone is not a session.
        let (Some(started), Some(updated)) = (t.first_ts, t.last_ts) else {
            return out;
        };
        if !t.events.iter().any(|e| matches!(e, Event::Call(_))) {
            return out;
        }
        let key = |stem: String| SessionKey {
            harness: HarnessId::Cla,
            id: stem,
        };
        // A subagent works for its parent's project, even from a worktree of its own.
        let project = parent
            .as_deref()
            .and_then(first_cwd)
            .or(t.first_cwd)
            .map(PathBuf::from);
        out.sessions.push(Session {
            key: key(stem(&file.path)),
            project,
            title: t.title.or(t.first_prompt),
            started,
            updated,
            parent: parent.map(|p| key(stem(&p))),
            events: t.events,
        });
        out
    }
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    out.sort();
    out
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// `*.jsonl`, minus the `.orphaned-` and `.superseded-` copies Claude Code sets aside.
fn is_transcript(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.is_file()
        && name.ends_with(".jsonl")
        && !name.contains(".orphaned-")
        && !name.contains(".superseded-")
}

/// `projects/<p>/<parent>/subagents/agent-x.jsonl` gives `projects/<p>/<parent>.jsonl`.
fn parent_transcript(path: &Path) -> Option<PathBuf> {
    let subagents = path.parent()?;
    if subagents.file_name()? != "subagents" {
        return None;
    }
    let parent = subagents.parent()?;
    let mut name = parent.file_name()?.to_os_string();
    name.push(".jsonl");
    Some(parent.with_file_name(name))
}

/// The folder a session was started in.
fn first_cwd(path: &Path) -> Option<String> {
    use std::io::{BufRead, BufReader};
    BufReader::new(fs::File::open(path).ok()?)
        .lines()
        .map_while(Result::ok)
        .filter_map(|l| serde_json::from_str::<Value>(&l).ok())
        .find(|v| matches!(str_at(v, "type"), Some("user" | "assistant")))
        .and_then(|v| str_at(&v, "cwd").map(str::to_owned))
}

fn str_at<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

#[derive(Default)]
struct Transcript {
    subagent: bool,
    events: Vec<Event>,
    first_cwd: Option<String>,
    title: Option<String>,
    first_prompt: Option<String>,
    first_ts: Option<DateTime<Utc>>,
    last_ts: Option<DateTime<Utc>>,
    /// `message.id` to its position in `events`: one response spans several lines.
    calls: HashMap<String, usize>,
    /// `tool_use` id to its position in `events`.
    tools: HashMap<String, usize>,
    /// `tool_use` id to when it really started, after any wait for permission. Often written
    /// before the `tool_use` itself.
    started: HashMap<String, DateTime<Utc>>,
    bad_lines: u32,
    first_bad: String,
}

impl Transcript {
    fn parse(&mut self, text: &str) {
        let complete = text.ends_with('\n');
        let mut lines = text.lines().enumerate().peekable();
        while let Some((n, line)) = lines.next() {
            if line.trim().is_empty() {
                continue;
            }
            // Records can be glued together on one line (`}{`).
            for value in serde_json::Deserializer::from_str(line).into_iter::<Value>() {
                match value {
                    Ok(v) => self.record(&v),
                    // The harness is still writing the last line.
                    Err(_) if !complete && lines.peek().is_none() => break,
                    Err(e) => {
                        if self.bad_lines == 0 {
                            self.first_bad = format!("line {}: {e}", n + 1);
                        }
                        self.bad_lines += 1;
                        break;
                    }
                }
            }
        }
    }

    fn record(&mut self, v: &Value) {
        // Old versions wrote subagents into their parent's transcript. Mixed in, they would look
        // like the parent losing its cache on every call.
        if !self.subagent && v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            return;
        }
        let ts = str_at(v, "timestamp")
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&Utc));
        match str_at(v, "type") {
            Some("assistant") => {
                self.seen(v, ts);
                if str_at(v, "error") == Some("rate_limit") {
                    self.events.push(Event::LimitReached { ts });
                } else if let Some(message) = v.get("message") {
                    self.assistant(message, ts);
                }
            }
            Some("user") => {
                self.seen(v, ts);
                self.user(v, ts);
            }
            Some("system") if str_at(v, "subtype") == Some("compact_boundary") => {
                self.compaction(ts)
            }
            Some("call-started") => {
                if let (Some(id), Some(ts)) = (str_at(v, "toolUseId"), ts) {
                    self.started.insert(id.to_owned(), ts);
                    if let Some(Event::Tool(tool)) =
                        self.tools.get(id).and_then(|&at| self.events.get_mut(at))
                    {
                        tool.started = Some(ts);
                    }
                }
            }
            Some("ai-title") => {
                if let Some(t) = str_at(v, "aiTitle") {
                    self.title = Some(t.to_owned());
                }
            }
            _ => {}
        }
    }

    fn seen(&mut self, v: &Value, ts: Option<DateTime<Utc>>) {
        if self.first_cwd.is_none() {
            self.first_cwd = str_at(v, "cwd").map(str::to_owned);
        }
        if let Some(ts) = ts {
            self.first_ts.get_or_insert(ts);
            self.last_ts = Some(self.last_ts.map_or(ts, |l| l.max(ts)));
        }
    }

    fn compaction(&mut self, ts: Option<DateTime<Utc>>) {
        // The boundary and its summary are two records of the same compaction.
        if !matches!(self.events.last(), Some(Event::Compaction { .. })) {
            self.events.push(Event::Compaction { ts });
        }
    }

    fn assistant(&mut self, message: &Value, ts: Option<DateTime<Utc>>) {
        let model = str_at(message, "model").unwrap_or_default();
        // `<synthetic>`: a message Claude Code wrote itself, such as an API error.
        if model.is_empty() || model.starts_with('<') {
            return;
        }
        let usage = message.get("usage").and_then(usage);
        let id = str_at(message, "id");
        match id.and_then(|id| self.calls.get(id)) {
            Some(&at) => {
                let last = at + 1 == self.events.len();
                if let Event::Call(call) = &mut self.events[at] {
                    call.usage = match (call.usage, usage) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (a, b) => a.or(b),
                    };
                    // Tools ran since: the response ended with its last line before them.
                    if last {
                        call.ts = ts.or(call.ts);
                    }
                }
            }
            None => {
                if let Some(id) = id {
                    self.calls.insert(id.to_owned(), self.events.len());
                }
                self.events.push(Event::Call(Call {
                    id: id.map(str::to_owned),
                    ts,
                    model: model.to_owned(),
                    usage,
                }));
            }
        }
        for block in blocks(message) {
            if str_at(block, "type") == Some("tool_use") {
                self.tool_use(block, ts);
            }
        }
    }

    fn tool_use(&mut self, block: &Value, ts: Option<DateTime<Utc>>) {
        let Some(id) = str_at(block, "id") else {
            return;
        };
        if self.tools.contains_key(id) {
            return;
        }
        let name = str_at(block, "name").unwrap_or("tool");
        let input = block.get("input").unwrap_or(&Value::Null);
        let kind = kind(name);
        let number = |key: &str| input.get(key).and_then(Value::as_u64);
        let range = match (number("offset"), number("limit")) {
            (None, None) => LineRange::Whole,
            (from, count) => {
                let from = from.unwrap_or(1).max(1);
                LineRange::Lines(
                    from,
                    count.map_or(u64::MAX, |n| from.saturating_add(n).saturating_sub(1)),
                )
            }
        };
        self.tools.insert(id.to_owned(), self.events.len());
        self.events.push(Event::Tool(ToolCall {
            name: name.to_owned(),
            kind,
            file: matches!(kind, ToolKind::Read | ToolKind::Edit)
                .then(|| {
                    ["file_path", "notebook_path", "path"]
                        .iter()
                        .find_map(|k| str_at(input, k))
                        .map(PathBuf::from)
                })
                .flatten(),
            range,
            command: (kind == ToolKind::Shell)
                .then(|| str_at(input, "command").map(str::to_owned))
                .flatten(),
            changed: vec![],
            background: input.get("run_in_background").and_then(Value::as_bool) == Some(true),
            output_tokens: 0,
            outcome: Outcome::Unknown,
            error: None,
            started: self.started.get(id).copied().or(ts),
            ended: None,
        }));
    }

    fn user(&mut self, v: &Value, ts: Option<DateTime<Utc>>) {
        if v.get("isCompactSummary").and_then(Value::as_bool) == Some(true) {
            return self.compaction(ts);
        }
        let Some(message) = v.get("message") else {
            return;
        };
        let mut text = message
            .get("content")
            .and_then(Value::as_str)
            .map(str::to_owned);
        for block in blocks(message) {
            match str_at(block, "type") {
                Some("tool_result") => self.tool_result(block, v.get("toolUseResult"), ts),
                Some("text") if text.is_none() => {
                    text = str_at(block, "text").map(str::to_owned);
                }
                _ => {}
            }
        }
        let meta = v.get("isMeta").and_then(Value::as_bool) == Some(true);
        let Some(text) = text.filter(|t| !meta && is_prompt(t)) else {
            return;
        };
        if self.first_prompt.is_none() {
            self.first_prompt = text
                .lines()
                .find(|l| !l.trim().is_empty())
                .map(|l| l.trim().to_owned());
        }
        self.events.push(Event::Prompt { ts });
    }

    fn tool_result(&mut self, block: &Value, result: Option<&Value>, ts: Option<DateTime<Utc>>) {
        let Some(&at) = str_at(block, "tool_use_id").and_then(|id| self.tools.get(id)) else {
            return;
        };
        let Some(Event::Tool(tool)) = self.events.get_mut(at) else {
            return;
        };
        let text = match block.get("content") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(parts)) => parts
                .iter()
                .filter_map(|p| str_at(p, "text"))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        tool.ended = ts;
        tool.output_tokens = estimate_tokens(&text);
        let interrupted = result
            .and_then(|r| r.get("interrupted"))
            .and_then(Value::as_bool)
            == Some(true);
        let failed = block.get("is_error").and_then(Value::as_bool) == Some(true);
        // A shell command that ran and failed says how it exited. Without that it was refused,
        // blocked or malformed, and never ran.
        let ran = tool.kind != ToolKind::Shell || text.starts_with("Exit code");
        tool.outcome = if interrupted || (failed && (!ran || is_refusal(&text))) {
            Outcome::Rejected
        } else if failed {
            Outcome::Failed
        } else {
            Outcome::Ok
        };
        // Files a shell command changed.
        if let Some(diff) = result.and_then(|r| r.get("bashEditDiff")) {
            tool.changed = ["changedFiles", "createdFiles", "deletedFiles"]
                .iter()
                .filter_map(|k| diff.get(k).and_then(Value::as_array))
                .flatten()
                .filter_map(|p| p.as_str().map(PathBuf::from))
                .collect();
        }
        // What was really read: a read without a range stops at the harness's own limit.
        let file = result.and_then(|r| r.get("file"));
        let number = |key: &str| file.and_then(|f| f.get(key)).and_then(Value::as_u64);
        if let (Some(from), Some(count)) = (number("startLine"), number("numLines")) {
            let whole = from <= 1 && number("totalLines").is_none_or(|total| count >= total);
            tool.range = if whole {
                LineRange::Whole
            } else {
                LineRange::Lines(from, from + count.max(1) - 1)
            };
        }
        if tool.outcome == Outcome::Failed {
            tool.error = Some(text);
        }
    }
}

/// The content blocks of a message; none when its content is a plain string.
fn blocks(message: &Value) -> &[Value] {
    message
        .get("content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn usage(v: &Value) -> Option<Usage> {
    let n = |v: &Value, key: &str| v.get(key).and_then(Value::as_u64).unwrap_or(0);
    v.as_object()?;
    let written = n(v, "cache_creation_input_tokens");
    let hour = v
        .get("cache_creation")
        .map_or(0, |c| n(c, "ephemeral_1h_input_tokens"))
        .min(written);
    Some(Usage {
        input: n(v, "input_tokens"),
        output: n(v, "output_tokens"),
        cache_read: n(v, "cache_read_input_tokens"),
        cache_write: written - hour,
        cache_write_1h: hour,
    })
}

fn kind(name: &str) -> ToolKind {
    match name {
        "Read" => ToolKind::Read,
        "Grep" | "Glob" | "LS" => ToolKind::Search,
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => ToolKind::Edit,
        "Bash" | "PowerShell" => ToolKind::Shell,
        "Task" | "Agent" => ToolKind::Subagent,
        n if n.starts_with("mcp__") => ToolKind::Mcp,
        _ => ToolKind::Other,
    }
}

/// The user's own words, not a slash command's record or a notice Claude Code injected.
fn is_prompt(text: &str) -> bool {
    let t = text.trim_start();
    !t.is_empty()
        && ![
            "<command-",
            "<local-command-",
            "<bash-",
            "<system-reminder>",
            "<task-notification>",
            "[Request interrupted",
            "Caveat: The messages below",
        ]
        .iter()
        .any(|p| t.starts_with(p))
}

fn is_refusal(text: &str) -> bool {
    text.contains("The user doesn't want to")
        || text.contains("[Request interrupted")
        || text.starts_with("Permission for this action was denied")
        || text.starts_with("Claude requested permissions")
}
