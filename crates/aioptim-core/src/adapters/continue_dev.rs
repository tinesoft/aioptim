//! Continue (`cnt`): one JSON file per session, in `~/.continue/sessions/`, written by its command
//! line and its editor extensions alike.
//!
//! See `.scratch/aioptim/research/harness-store-continue.md`. Only the command line records
//! tokens: for each response, and one sum for the session. No message has a time.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::common::{content_text, entries, str_at, u64_at, ParseErrors};
use super::events::Events;
use super::{Adapter, ReadFile, StoreFile};
use crate::model::{
    Call, Event, HarnessId, LineRange, Outcome, Session, ToolCall, ToolKind, Usage,
};
use crate::Env;

pub(crate) struct Continue;

const INDEX: &str = "sessions.json";

impl Adapter for Continue {
    fn harness(&self) -> HarnessId {
        HarnessId::Cnt
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        let root = env.var("CONTINUE_GLOBAL_DIR").map(PathBuf::from);
        let root = root.unwrap_or_else(|| env.home().join(".continue"));
        vec![root.join("sessions")]
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        self.stores(env)
            .iter()
            .flat_map(|s| entries(s))
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .filter(|p| p.file_name().is_some_and(|n| n != INDEX))
            .map(StoreFile::file)
            .collect()
    }

    fn read(&self, file: &StoreFile, _: &Path, _: Option<&HashSet<&str>>) -> ReadFile {
        let bytes = match fs::read(&file.path) {
            Ok(bytes) => bytes,
            Err(e) => return ReadFile::unreadable(&file.path, e.to_string()),
        };
        let mut out = ReadFile::default();
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(v) => out.sessions.extend(session(&v, &file.path)),
            // Continue writes the whole file again each time, so it can be cut short.
            Err(e) => {
                let mut errors = ParseErrors::default();
                errors.add(|| e.to_string());
                out.warnings.extend(errors.warning());
            }
        }
        out
    }
}

fn session(v: &Value, path: &Path) -> Option<Session> {
    let id = str_at(v, "sessionId").map(str::to_owned);
    let id = id.or_else(|| Some(path.file_stem()?.to_string_lossy().into_owned()))?;
    let cwd = str_at(v, "workspaceDirectory").and_then(folder);
    let mut events = Events::default();
    let written = fs::metadata(path).and_then(|m| m.modified()).ok();
    events.seen(written.map(DateTime::<Utc>::from));
    events.seen(created(path, &id));

    // A fork copies the conversation under another id: the text up to a response names it.
    let mut so_far = blake3::Hasher::new();
    for item in v.get("history").and_then(Value::as_array)? {
        let message = item.get("message").unwrap_or(&Value::Null);
        so_far.update(message.to_string().as_bytes());
        let summary = str_at(item, "conversationSummary");
        let text = content_text(message.get("content"));
        match str_at(message, "role").unwrap_or_default() {
            "user" => events.prompt(&text, None),
            // The command line puts the summary in a message of its own.
            "assistant" if summary.is_some_and(|s| s == text) => {}
            "assistant" => {
                events.call(Call {
                    id: Some(format!("cnt {}", so_far.finalize().to_hex())),
                    ts: None,
                    model: model(item, v).to_owned(),
                    usage: message.get("usage").and_then(usage),
                });
                let states = item.get("toolCallStates").and_then(Value::as_array);
                for state in states.into_iter().flatten() {
                    events.ask(str_at(state, "toolCallId"), tool(state, cwd.as_deref()));
                }
            }
            "tool" => {
                let tool = str_at(message, "toolCallId").and_then(|id| events.tool(id));
                if let Some(tool) = tool.filter(|t| t.outcome == Outcome::Unknown) {
                    tool.answered(&text, Outcome::Ok, None);
                }
            }
            _ => {}
        }
        // The editor extensions put it on the last message that it replaces.
        if summary.is_some() {
            events.compaction(None);
        }
    }
    events.list.extend(rest(v, &events.list));
    let title =
        str_at(v, "title").filter(|t| !matches!(*t, "" | "New Session" | "Untitled Session"));
    let title = title.map(str::to_owned);
    events.session(HarnessId::Cnt, id, cwd, title, None)
}

/// When the session was first saved, from the index of all sessions.
fn created(path: &Path, id: &str) -> Option<DateTime<Utc>> {
    let index = fs::read(path.with_file_name(INDEX)).ok()?;
    let index: Value = serde_json::from_slice(&index).ok()?;
    let ours = |s: &&Value| str_at(s, "sessionId") == Some(id);
    let ms = str_at(index.as_array()?.iter().find(ours)?, "dateCreated")?;
    DateTime::from_timestamp_millis(ms.parse().ok()?)
}

/// The session's sum has more than its messages: the requests for a summary, those of subagents,
/// and the responses a summary replaced.
fn rest(v: &Value, events: &[Event]) -> Option<Event> {
    let sum = v.get("usage").and_then(usage)?;
    let mut listed = Usage::default();
    let mut models = BTreeSet::new();
    for event in events {
        if let Event::Call(call) = event {
            models.insert(call.model.as_str());
            let u = call.usage.unwrap_or_default();
            listed.input += u.input;
            listed.output += u.output;
            listed.cache_read += u.cache_read;
            listed.cache_write += u.cache_write;
        }
    }
    let usage = Usage {
        input: sum.input.saturating_sub(listed.input),
        output: sum.output.saturating_sub(listed.output),
        cache_read: sum.cache_read.saturating_sub(listed.cache_read),
        cache_write: sum.cache_write.saturating_sub(listed.cache_write),
        ..Usage::default()
    };
    // With more than one model, nothing says which used these.
    let model = match models.len() {
        1 => models.into_iter().collect(),
        _ => String::new(),
    };
    (usage != Usage::default()).then_some(Event::Total { model, usage })
}

fn model<'a>(item: &'a Value, session: &'a Value) -> &'a str {
    let log = item.pointer("/promptLogs/0/modelTitle");
    log.and_then(Value::as_str)
        .or(str_at(session, "chatModelTitle"))
        .unwrap_or_default()
}

/// Anthropic's prompt leaves out the cached tokens. With OpenAI's, Continue doesn't record which
/// were cached, so all count as fresh.
fn usage(u: &Value) -> Option<Usage> {
    let details = u.get("promptTokensDetails").unwrap_or(&Value::Null);
    let usage = Usage {
        input: u64_at(u, "promptTokens"),
        output: u64_at(u, "completionTokens"),
        cache_read: u64_at(details, "cachedTokens"),
        cache_write: u64_at(details, "cacheWriteTokens"),
        ..Usage::default()
    };
    (usage != Usage::default()).then_some(usage)
}

fn tool(state: &Value, cwd: Option<&Path>) -> ToolCall {
    let function = state.pointer("/toolCall/function").unwrap_or(&Value::Null);
    let name = str_at(function, "name").unwrap_or("tool");
    let written = str_at(function, "arguments").unwrap_or_default();
    let written: Value = serde_json::from_str(written).unwrap_or_default();
    let args = state.get("parsedArgs").filter(|a| a.is_object());
    let args = args.unwrap_or(&written);

    let mcp = state.pointer("/tool/uri").and_then(Value::as_str);
    let kind = match name {
        _ if mcp.is_some_and(|uri| uri.starts_with("mcp://")) => ToolKind::Mcp,
        "Read" | "read_file" | "read_file_range" => ToolKind::Read,
        "Search" | "List" | "grep_search" | "file_glob_search" | "ls" | "codebase" => {
            ToolKind::Search
        }
        "Edit"
        | "MultiEdit"
        | "Write"
        | "edit_existing_file"
        | "single_find_and_replace"
        | "multi_edit"
        | "create_new_file" => ToolKind::Edit,
        "Bash" | "run_terminal_command" => ToolKind::Shell,
        "Subagent" => ToolKind::Subagent,
        _ => ToolKind::Other,
    };
    let mut tool = ToolCall::new(name, kind);
    let file = str_at(args, "filepath").or_else(|| str_at(args, "file_path"));
    let file = file.map(|f| local(f).unwrap_or_else(|| f.to_owned()));
    tool.about(file.as_deref(), cwd);
    tool.replaces(args);
    if kind == ToolKind::Shell {
        tool.command = str_at(args, "command").map(str::to_owned);
        let wait = args.get("waitForCompletion").and_then(Value::as_bool);
        tool.background = wait == Some(false);
    }
    let number = |key: &str| args.get(key).and_then(Value::as_u64);
    if let (Some(from), Some(to)) = (number("startLine"), number("endLine")) {
        tool.range = LineRange::Lines(from, to);
    }

    let output = state.get("output").and_then(Value::as_array);
    let output = output.into_iter().flatten();
    let status = |o: &Value| str_at(o, "status").is_some_and(|s| s.starts_with("Command failed"));
    let failed = output.clone().any(status);
    let texts: Vec<&str> = output.filter_map(|o| str_at(o, "content")).collect();
    let outcome = match str_at(state, "status").unwrap_or_default() {
        "done" if failed => Outcome::Failed,
        "done" => Outcome::Ok,
        "errored" => Outcome::Failed,
        "canceled" => Outcome::Rejected,
        _ => Outcome::Unknown,
    };
    if outcome != Outcome::Unknown {
        tool.answered(&texts.join("\n"), outcome, None);
        // `Error (exit code 2): <stderr>`
        tool.error = tool.error.map(|e| match e.split_once("): ") {
            Some((head, rest)) if head.starts_with("Error (exit code ") => rest.to_owned(),
            _ => e,
        });
    }
    tool
}

/// A path from the command line, or a URI from an editor. Empty when no folder was open.
fn folder(text: &str) -> Option<PathBuf> {
    if text.is_empty() {
        return None;
    }
    Some(local(text).map_or_else(|| text.into(), PathBuf::from))
}

/// The path in a `file://` or `vscode-remote://` URI.
fn local(uri: &str) -> Option<String> {
    let rest = uri
        .strip_prefix("file://")
        .or_else(|| uri.strip_prefix("vscode-remote://"))?;
    let path = decode(&rest[rest.find('/')?..]);
    // `/c:/code` on Windows.
    let drive = path.as_bytes().get(2) == Some(&b':');
    Some(if drive { path[1..].to_owned() } else { path })
}

/// Undoes percent-encoding.
fn decode(text: &str) -> String {
    let mut out = vec![];
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        let mut ahead = bytes.clone();
        let mut digit = || (ahead.next()? as char).to_digit(16);
        match (b, digit(), digit()) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                bytes.nth(1);
            }
            _ => out.push(b),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
