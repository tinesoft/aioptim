//! Qwen Code (`qwn`): one JSONL transcript per session, in
//! `<runtime folder>/projects/<project>/chats/`. Subagents have their own in
//! `projects/<project>/subagents/<parent>/`.
//!
//! See `.scratch/aioptim/research/harness-store-qwen-code.md`. `assistant` records hold the calls
//! with their tokens. `ui_telemetry` records add when each tool really ran, and the tokens of
//! requests that aren't part of the conversation, such as a compaction. Newer versions keep them
//! in `<session>.telemetry.json`, beside the transcript.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::common::{entries, parse_ts, records, str_at, u64_at};
use super::events::Events;
use super::{Adapter, AdapterWarning, ReadFile, StoreFile};
use crate::model::{
    estimate_tokens, Call, Event, HarnessId, LineRange, Outcome, Session, ToolCall, ToolKind, Usage,
};
use crate::Env;

pub(crate) struct QwenCode;

const OUTPUT: &str = "Output (stdout and stderr combined): ";

impl Adapter for QwenCode {
    fn harness(&self) -> HarnessId {
        HarnessId::Qwn
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        let under_home = |path: &str| match path.strip_prefix("~/") {
            Some(rest) => env.home().join(rest),
            None => PathBuf::from(path),
        };
        let home = env
            .var("QWEN_HOME")
            .map_or_else(|| env.home().join(".qwen"), under_home);
        // Sessions written before the setting changed stay where they were.
        let mut roots = vec![home.clone()];
        roots.extend(env.var("QWEN_RUNTIME_DIR").map(under_home));
        let settings = fs::read_to_string(home.join("settings.json")).unwrap_or_default();
        let settings: Value = serde_json::from_str(&settings).unwrap_or_default();
        // A relative one is a folder in each project, which nothing here lists.
        roots.extend(
            settings
                .pointer("/advanced/runtimeOutputDir")
                .and_then(Value::as_str)
                .map(under_home)
                .filter(|p| p.is_absolute()),
        );
        let mut stores: Vec<PathBuf> = vec![];
        for store in roots.into_iter().map(|r| r.join("projects")) {
            if !stores.contains(&store) {
                stores.push(store);
            }
        }
        stores
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        let mut files = vec![];
        for project in self.stores(env).iter().flat_map(|s| entries(s)) {
            let chats = project.join("chats");
            files.extend(entries(&chats).into_iter().filter(|p| is_session(p)));
            files.extend(
                entries(&chats.join("archive"))
                    .into_iter()
                    .filter(|p| is_session(p)),
            );
            files.extend(
                entries(&project.join("subagents"))
                    .iter()
                    .flat_map(|parent| entries(parent))
                    .filter(|p| p.extension().is_some_and(|e| e == "jsonl")),
            );
        }
        files
            .into_iter()
            .map(|path| {
                let beside = ["telemetry.json", "meta.json"].map(|e| path.with_extension(e));
                StoreFile::file(path).with(beside.into())
            })
            .collect()
    }

    fn read(&self, file: &StoreFile, _: &Path, _: Option<&HashSet<&str>>) -> ReadFile {
        let text = match fs::read(&file.path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) => return ReadFile::unreadable(&file.path, e.to_string()),
        };
        let mut out = ReadFile::default();
        let parent = parent(&file.path);
        let mut t = Transcript::default();
        if parent.is_some() {
            // Its records don't name the model.
            let meta = fs::read_to_string(file.path.with_extension("meta.json"));
            let meta: Value = serde_json::from_str(&meta.unwrap_or_default()).unwrap_or_default();
            t.model = str_at(&meta, "model").unwrap_or_default().to_owned();
            t.subagent = str_at(&meta, "agentType").map(str::to_owned);
        } else if let Ok(telemetry) = fs::read(file.path.with_extension("telemetry.json")) {
            records(&String::from_utf8_lossy(&telemetry), |v| t.telemetry(v));
        }
        out.warnings.extend(records(&text, |v| t.record(v)));
        if t.managed {
            out.warnings.push(AdapterWarning::UnknownFormat {
                what: "managed session".to_owned(),
            });
            return out;
        }
        out.sessions.extend(t.finish(&file.path, parent));
        out
    }
}

/// `<uuid>.jsonl`; other files beside it hold a session's title, status and telemetry.
fn is_session(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    name.strip_suffix(".jsonl").is_some_and(|id| {
        (32..=36).contains(&id.len()) && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
    })
}

/// `projects/<p>/subagents/<parent>/agent-x.jsonl` gives `<parent>`.
fn parent(path: &Path) -> Option<String> {
    let folder = path.parent()?;
    (folder.parent()?.file_name()? == "subagents")
        .then(|| folder.file_name().unwrap_or_default().to_string_lossy())
        .map(|name| name.into_owned())
}

#[derive(Default)]
struct Transcript {
    events: Events,
    cwd: Option<PathBuf>,
    title: Option<String>,
    /// The kind of subagent.
    subagent: Option<String>,
    /// The size of the last text the model wrote: what a subagent returns.
    last_text: Option<u64>,
    /// For records that don't name one.
    model: String,
    /// Tool call id to when it really ran, without the wait for permission.
    ran: HashMap<String, (DateTime<Utc>, DateTime<Utc>)>,
    /// Requests outside the conversation: when they ended, their model and tokens.
    aside: Vec<(DateTime<Utc>, String, Usage)>,
    managed: bool,
}

impl Transcript {
    fn record(&mut self, r: &Value) {
        let ts = str_at(r, "timestamp").and_then(parse_ts);
        let subtype = str_at(r, "subtype");
        self.events.seen(ts);
        if self.cwd.is_none() {
            self.cwd = str_at(r, "cwd").map(PathBuf::from);
        }
        match (str_at(r, "type").unwrap_or_default(), subtype) {
            // Every other subtype is written by Qwen Code or another agent.
            ("user", None | Some("mid_turn_user_message")) => {
                if matches!(str_at(r, "provenance"), None | Some("real_user")) {
                    self.events.prompt(&text(r), ts);
                }
            }
            ("assistant", None) => self.assistant(r, ts),
            ("tool_result", _) => self.result(r, ts),
            ("system", Some("ui_telemetry")) => self.telemetry(r),
            // The second drops old tool results from the context.
            ("system", Some("chat_compression" | "microcompaction")) => {
                self.events.compaction(ts);
            }
            ("system", Some("custom_title")) => {
                let title = r.pointer("/systemPayload/customTitle");
                self.title = title.and_then(Value::as_str).map(str::to_owned);
            }
            ("system", Some(kind)) if kind.starts_with("managed_session") => self.managed = true,
            _ => {}
        }
    }

    fn assistant(&mut self, r: &Value, ts: Option<DateTime<Utc>>) {
        let usage = r.get("usageMetadata").and_then(usage);
        // A subagent's tools follow in records of their own.
        match self.events.open_call() {
            Some(call) if usage.is_none() || call.usage.is_none() => {
                call.usage = call.usage.or(usage);
                call.ts = call.ts.max(ts);
            }
            _ => self.events.call(Call {
                // A branch copies its records with their ids.
                id: str_at(r, "uuid").map(|id| format!("qwn {id}")),
                ts,
                model: str_at(r, "model").unwrap_or(&self.model).to_owned(),
                usage,
            }),
        }
        for part in parts(r) {
            let thought = part.get("thought").and_then(Value::as_bool) == Some(true);
            if let (Some(text), false) = (str_at(part, "text"), thought) {
                self.last_text = Some(estimate_tokens(text));
            }
            if let Some(call) = part.get("functionCall") {
                let mut name = str_at(call, "name").unwrap_or("tool");
                let mut args = call.get("args").unwrap_or(&Value::Null);
                // Tools the model wasn't told about up front are called through this one.
                if name == "tool_call" {
                    name = str_at(args, "name").unwrap_or(name);
                    args = args.get("arguments").unwrap_or(args);
                }
                let mut tool = tool(name, args, self.cwd.as_deref());
                tool.started = ts;
                self.events.ask(str_at(call, "id"), tool);
            }
        }
    }

    fn result(&mut self, r: &Value, ts: Option<DateTime<Utc>>) {
        let result = r.get("toolCallResult").unwrap_or(&Value::Null);
        for part in parts(r) {
            let Some(response) = part.get("functionResponse") else {
                continue;
            };
            let Some(tool) = str_at(response, "id").and_then(|id| self.events.tool(id)) else {
                continue;
            };
            let said = |key: &str| {
                let body = response.get("response")?;
                str_at(body, key)
            };
            let text = said("error").or(said("output")).unwrap_or_default();
            let refused = str_at(result, "status") == Some("cancelled")
                || str_at(result, "executionStatus") == Some("not_started")
                || text.contains("[Operation Cancelled]");
            // Older versions call a command that exits with an error a success.
            let failed = said("error").is_some()
                || str_at(result, "status") == Some("error")
                || (tool.kind == ToolKind::Shell && exit_code(text).is_some_and(|c| c != 0));
            let outcome = match (refused, failed) {
                (true, _) => Outcome::Rejected,
                (_, true) => Outcome::Failed,
                _ => Outcome::Ok,
            };
            tool.answered(text, outcome, ts);
            if outcome == Outcome::Failed && tool.kind == ToolKind::Shell {
                tool.error = Some(shell_output(text).to_owned());
            }
            if tool.kind == ToolKind::Read {
                if let Some((range, total)) = shown(text) {
                    (tool.range, tool.total_lines) = (range, total);
                }
            }
        }
    }

    fn telemetry(&mut self, r: &Value) {
        let Some(event) = r.pointer("/systemPayload/uiEvent") else {
            return;
        };
        let time = |key: &str| {
            let ms = event.get(key)?.as_i64()?;
            DateTime::from_timestamp_millis(ms)
        };
        let ts = str_at(r, "timestamp").and_then(parse_ts);
        let is = |key: &str| event.get(key).and_then(Value::as_bool) == Some(true);
        match str_at(event, "event.name").unwrap_or_default() {
            "tool_lifecycle" => {
                if let (Some(id), Some(from), Some(to)) =
                    (str_at(event, "callId"), time("startedAt"), time("endedAt"))
                {
                    self.ran.insert(id.to_owned(), (from, to));
                }
            }
            // The wait for permission is in its duration.
            "qwen-code.tool_call" if str_at(event, "decision") == Some("auto_accept") => {
                if let (Some(id), Some(from)) = (str_at(event, "call_id"), time("started_at_ms")) {
                    let to = from + chrono::Duration::milliseconds(ms_at(event, "duration_ms"));
                    self.ran.entry(id.to_owned()).or_insert((from, to));
                }
            }
            "qwen-code.api_response" => {
                let compacting =
                    str_at(event, "prompt_id").is_some_and(|id| id.starts_with("compress-"));
                if let (true, Some(ts)) = (
                    compacting || is("timing_excluded") || is("permission_classifier"),
                    ts,
                ) {
                    let model = str_at(event, "model").unwrap_or_default().to_owned();
                    self.aside.push((ts, model, aside_usage(event)));
                }
            }
            _ => {}
        }
    }

    fn finish(mut self, path: &Path, parent: Option<String>) -> Option<Session> {
        for (id, (from, to)) in self.ran {
            let alone = self.events.alone(&id);
            if let Some(tool) = self.events.tool(&id) {
                // With others, the wait may be for them.
                let waited = tool.started.filter(|_| alone).map(|asked| from - asked);
                tool.waited_ms = waited.map(|w| w.num_milliseconds().max(0) as u64);
                (tool.started, tool.ended) = (Some(from), Some(to));
            }
        }
        // In their place, so that a branch doesn't count the copied ones again.
        for (ts, model, usage) in self.aside {
            let list = &mut self.events.list;
            let at = list.iter().position(|e| e.ts() > Some(ts));
            list.insert(at.unwrap_or(list.len()), Event::Total { model, usage });
        }
        let id = path.file_stem()?.to_string_lossy().into_owned();
        let project = self.cwd.map(|cwd| repo(&cwd));
        let returned = self.last_text.filter(|_| parent.is_some());
        let session = self
            .events
            .session(HarnessId::Qwn, id, project, self.title, parent)?;
        Some(Session {
            subagent: self.subagent,
            returned_tokens: returned,
            ..session
        })
    }
}

/// `<repo>/.qwen/worktrees/<name>` is a worktree that Qwen Code made: it belongs to the repo.
fn repo(cwd: &Path) -> PathBuf {
    cwd.ancestors()
        .find(|a| a.ends_with(".qwen/worktrees"))
        .and_then(|a| a.parent()?.parent())
        .unwrap_or(cwd)
        .to_path_buf()
}

fn ms_at(v: &Value, key: &str) -> i64 {
    u64_at(v, key).try_into().unwrap_or(0)
}

fn parts(r: &Value) -> impl Iterator<Item = &Value> {
    r.pointer("/message/parts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn text(r: &Value) -> String {
    parts(r)
        .filter_map(|p| str_at(p, "text"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The prompt has the cached tokens in it. Cache writes aren't recorded. Some providers count the
/// reasoning in the output and some beside it, so the total decides.
fn split(prompt: u64, cached: u64, output: u64, total: u64) -> Usage {
    Usage {
        input: prompt.saturating_sub(cached),
        output: output.max(total.saturating_sub(prompt)),
        cache_read: cached,
        ..Usage::default()
    }
}

fn usage(u: &Value) -> Option<Usage> {
    u.get("promptTokenCount")?;
    Some(split(
        u64_at(u, "promptTokenCount"),
        u64_at(u, "cachedContentTokenCount"),
        u64_at(u, "candidatesTokenCount"),
        u64_at(u, "totalTokenCount"),
    ))
}

fn aside_usage(event: &Value) -> Usage {
    split(
        u64_at(event, "input_token_count"),
        u64_at(event, "cached_content_token_count"),
        u64_at(event, "output_token_count"),
        u64_at(event, "total_token_count"),
    )
}

fn tool(name: &str, args: &Value, cwd: Option<&Path>) -> ToolCall {
    let kind = match name {
        "read_file" => ToolKind::Read,
        "grep_search" | "glob" | "list_directory" => ToolKind::Search,
        "edit" | "write_file" | "notebook_edit" => ToolKind::Edit,
        "run_shell_command" => ToolKind::Shell,
        "agent" => ToolKind::Subagent,
        n if n.starts_with("mcp__") => ToolKind::Mcp,
        _ => ToolKind::Other,
    };
    let mut tool = ToolCall::new(name, kind);
    tool.about(
        str_at(args, "file_path").or_else(|| str_at(args, "notebook_path")),
        cwd,
    );
    tool.replaces(args);
    if kind == ToolKind::Shell {
        tool.command = str_at(args, "command").map(str::to_owned);
        tool.background = args.get("is_background").and_then(Value::as_bool) == Some(true);
    }
    let number = |key: &str| args.get(key).and_then(Value::as_u64);
    // The offset counts from 0.
    let (from, count) = (number("offset"), number("limit"));
    if from.is_some() || count.is_some() {
        let from = from.unwrap_or(0) + 1;
        let to = count.map_or(u64::MAX, |n| from.saturating_add(n).saturating_sub(1));
        tool.range = LineRange::Lines(from, to);
    }
    tool
}

/// `Showing lines 1-200 of 900 total lines.` starts a read that was cut. The total can be
/// `at least 900`.
fn shown(text: &str) -> Option<(LineRange, Option<u64>)> {
    let (lines, rest) = text.strip_prefix("Showing lines ")?.split_once(" of ")?;
    let (from, to) = lines.split_once('-')?;
    let range = LineRange::Lines(from.parse().ok()?, to.parse().ok()?);
    let total = rest.split(' ').next().and_then(|n| n.parse().ok());
    Some((range, total))
}

/// What a command printed, out of the fields Qwen Code puts around it.
fn shell_output(text: &str) -> &str {
    let Some((_, rest)) = text.split_once(OUTPUT) else {
        return text;
    };
    let output = rest.split("\nExecution Error: ").next().unwrap_or(rest);
    if output == "(empty)" {
        ""
    } else {
        output
    }
}

fn exit_code(text: &str) -> Option<i64> {
    let (_, rest) = text.rsplit_once("\nExit Code: ")?;
    rest.lines().next()?.trim().parse().ok()
}
