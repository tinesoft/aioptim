//! Factory Droid (`fdr`): one JSONL transcript per session, in
//! `~/.factory/sessions/<project>/<session>.jsonl`, with its settings and the sum of its tokens
//! beside it in `<session>.settings.json`.
//!
//! See `.scratch/aioptim/research/harness-store-factory-droid.md`. Droid is closed source: what
//! is read here is in its documentation, or in several tools that read real sessions.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::common::{content_text, entries, parse_ts, patched, records, str_at, u64_at};
use super::events::Events;
use super::{Adapter, ReadFile, StoreFile};
use crate::model::{
    Call, Event, HarnessId, LineRange, Outcome, Session, ToolCall, ToolKind, Usage,
};
use crate::Env;

pub(crate) struct FactoryDroid;

impl Adapter for FactoryDroid {
    fn harness(&self) -> HarnessId {
        HarnessId::Fdr
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        vec![env.home().join(".factory/sessions")]
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        let mut files = vec![];
        for path in self.stores(env).iter().flat_map(|s| entries(s)) {
            // Older sessions are not in a project's folder.
            if path.is_dir() {
                files.extend(entries(&path));
            } else {
                files.push(path);
            }
        }
        files.retain(|p| p.extension().is_some_and(|e| e == "jsonl"));
        files
            .into_iter()
            .map(|path| {
                let settings = path.with_extension("settings.json");
                StoreFile::file(path).with(vec![settings])
            })
            .collect()
    }

    fn read(&self, file: &StoreFile, _: &Path, _: Option<&HashSet<&str>>) -> ReadFile {
        let text = match fs::read(&file.path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) => return ReadFile::unreadable(&file.path, e.to_string()),
        };
        let mut out = ReadFile::default();
        let mut t = Transcript::default();
        out.warnings.extend(records(&text, |v| t.record(v)));
        let settings = fs::read_to_string(file.path.with_extension("settings.json"));
        let settings = serde_json::from_str(&settings.unwrap_or_default()).unwrap_or_default();
        out.sessions.extend(t.finish(&file.path, &settings));
        out
    }
}

#[derive(Default)]
struct Transcript {
    events: Events,
    cwd: Option<PathBuf>,
    title: Option<String>,
    parent: Option<String>,
}

impl Transcript {
    fn record(&mut self, r: &Value) {
        let ts = time(r);
        self.events.seen(ts);
        match str_at(r, "type").unwrap_or_default() {
            "session_start" => {
                self.cwd = str_at(r, "cwd").map(PathBuf::from);
                let title = str_at(r, "sessionTitle").or(str_at(r, "title"));
                self.title = title.filter(|t| !t.is_empty()).map(str::to_owned);
                self.parent = str_at(r, "callingSessionId").map(str::to_owned);
            }
            // Some subagents write the message in the record itself.
            "message" => {
                let message = r.get("message").filter(|m| m.is_object()).unwrap_or(r);
                match str_at(message, "role") {
                    Some("user") => self.user(message, ts),
                    Some("assistant") => self.assistant(r, message, ts),
                    _ => {}
                }
            }
            "compaction_state" => self.events.compaction(ts),
            _ => {}
        }
    }

    fn user(&mut self, message: &Value, ts: Option<DateTime<Utc>>) {
        for block in blocks(message) {
            if str_at(block, "type") == Some("tool_result") {
                self.result(block, ts);
            }
        }
        // Text for the model alone, or for the user alone, isn't a prompt.
        if message.get("visibility").is_some_and(|v| !v.is_null()) {
            return;
        }
        let said = texts(message).into_iter();
        let mut said = said.filter(|t| !t.trim_start().starts_with("<system-reminder>"));
        if let Some(text) = said.find(|t| !t.trim().is_empty()) {
            self.events.prompt(text, ts);
        }
    }

    fn assistant(&mut self, r: &Value, message: &Value, ts: Option<DateTime<Utc>>) {
        let asked = blocks(message).any(|b| str_at(b, "type") != Some("text"));
        // Droid adds empty ones, and some that only the user sees, without a call.
        if str_at(message, "visibility") == Some("user_only")
            || !(asked || texts(message).iter().any(|t| !t.trim().is_empty()))
        {
            return;
        }
        self.events.call(Call {
            id: str_at(r, "id").map(|id| format!("fdr {id}")),
            ts,
            model: str_at(message, "modelId").unwrap_or_default().to_owned(),
            // Only the session's sum is recorded.
            usage: None,
        });
        for block in blocks(message) {
            if str_at(block, "type") == Some("tool_use") {
                let mut tool = tool(
                    str_at(block, "name").unwrap_or("tool"),
                    block.get("input").unwrap_or(&Value::Null),
                    self.cwd.as_deref(),
                );
                tool.started = ts;
                self.events.ask(str_at(block, "id"), tool);
            }
        }
    }

    fn result(&mut self, block: &Value, ts: Option<DateTime<Utc>>) {
        let Some(tool) = str_at(block, "tool_use_id").and_then(|id| self.events.tool(id)) else {
            return;
        };
        let text = content_text(block.get("content"));
        let (output, exit) = match tool.kind {
            ToolKind::Shell => exited(&text),
            _ => (text.as_str(), None),
        };
        let refused = text.contains("cancelled by user") || text.contains("rejected by user");
        let error = block.get("is_error").and_then(Value::as_bool) == Some(true);
        let outcome = match (error, exit) {
            (true, _) if refused => Outcome::Rejected,
            (true, _) => Outcome::Failed,
            (_, Some(code)) if code != 0 => Outcome::Failed,
            _ => Outcome::Ok,
        };
        tool.answered(&text, outcome, ts);
        if outcome == Outcome::Failed {
            tool.error = Some(output.to_owned());
        }
        if outcome != Outcome::Ok {
            tool.changed.clear();
        }
    }

    fn finish(mut self, path: &Path, settings: &Value) -> Option<Session> {
        if let Some(usage) = settings.get("tokenUsage").and_then(usage) {
            let model = self.model(settings);
            self.events.list.push(Event::Total { model, usage });
        }
        // Where some versions keep it.
        let tags = settings.get("tags").and_then(Value::as_array);
        let tagged = tags.into_iter().flatten().find_map(|tag| {
            let id = tag.pointer("/metadata/callingSessionId")?;
            id.as_str().map(str::to_owned)
        });
        let id = path.file_stem()?.to_string_lossy().into_owned();
        self.events.session(
            HarnessId::Fdr,
            id,
            self.cwd,
            self.title,
            self.parent.or(tagged),
        )
    }

    /// The model that used the session's tokens. With more than one, nothing says which used how
    /// many, so it is unknown.
    fn model(&self, settings: &Value) -> String {
        let used: BTreeSet<&str> = self
            .events
            .list
            .iter()
            .filter_map(|e| match e {
                Event::Call(call) if !call.model.is_empty() => Some(call.model.as_str()),
                _ => None,
            })
            .collect();
        match used.len() {
            0 => str_at(settings, "model").unwrap_or_default().to_owned(),
            1 => used.into_iter().collect(),
            _ => String::new(),
        }
    }
}

/// Text, or milliseconds in some subagents.
fn time(r: &Value) -> Option<DateTime<Utc>> {
    match r.get("timestamp")? {
        Value::String(s) => parse_ts(s),
        ms => DateTime::from_timestamp_millis(ms.as_i64()?),
    }
}

fn blocks(message: &Value) -> impl Iterator<Item = &Value> {
    let content = message.get("content").and_then(Value::as_array);
    content.into_iter().flatten()
}

fn texts(message: &Value) -> Vec<&str> {
    match str_at(message, "content").or(str_at(message, "text")) {
        Some(text) => vec![text],
        None => blocks(message).filter_map(|b| str_at(b, "text")).collect(),
    }
}

/// Droid also records thinking tokens. Nothing says whether they are in the output, so they are
/// left out rather than counted twice.
fn usage(u: &Value) -> Option<Usage> {
    let usage = Usage {
        input: u64_at(u, "inputTokens"),
        output: u64_at(u, "outputTokens"),
        cache_read: u64_at(u, "cacheReadTokens"),
        cache_write: u64_at(u, "cacheCreationTokens"),
        ..Usage::default()
    };
    (usage != Usage::default()).then_some(usage)
}

fn tool(name: &str, input: &Value, cwd: Option<&Path>) -> ToolCall {
    let kind = match name {
        "Read" => ToolKind::Read,
        "Grep" | "Glob" | "LS" => ToolKind::Search,
        "Edit" | "MultiEdit" | "Create" | "Write" | "ApplyPatch" => ToolKind::Edit,
        "Execute" => ToolKind::Shell,
        "Task" => ToolKind::Subagent,
        // `<server>___<tool>`
        n if n.contains("___") || n.starts_with("mcp__") => ToolKind::Mcp,
        _ => ToolKind::Other,
    };
    let mut tool = ToolCall::new(name, kind);
    tool.about(str_at(input, "file_path"), cwd);
    if name == "ApplyPatch" {
        let patch = str_at(input, "input").or(str_at(input, "patch"));
        tool.changed = patched(patch.unwrap_or_default())
            .map(|f| cwd.map_or_else(|| f.into(), |cwd| cwd.join(f)))
            .collect();
        tool.file = tool.changed.first().cloned();
    }
    if kind == ToolKind::Shell {
        tool.command = str_at(input, "command").map(str::to_owned);
        tool.background = input.get("fireAndForget").and_then(Value::as_bool) == Some(true);
    }
    let number = |key: &str| input.get(key).and_then(Value::as_u64);
    let (from, count) = (number("offset"), number("limit"));
    if kind == ToolKind::Read && (from.is_some() || count.is_some()) {
        // Where the count starts isn't documented. One line more or less changes no finding.
        let from = from.unwrap_or(0) + 1;
        let to = count.map_or(u64::MAX, |n| from.saturating_add(n).saturating_sub(1));
        tool.range = LineRange::Lines(from, to);
    }
    tool
}

/// A command's output and its exit code, which Droid adds as `[Process exited with code N]`.
fn exited(text: &str) -> (&str, Option<i64>) {
    let last = text
        .trim_end()
        .strip_suffix(']')
        .and_then(|t| t.rsplit_once("[Process exited with code "));
    match last {
        Some((output, code)) => (output.trim_end(), code.parse().ok()),
        None => (text, None),
    }
}
