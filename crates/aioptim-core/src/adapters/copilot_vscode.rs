//! Copilot in VS Code (`cpv`): one file per session, in the folder VS Code keeps for each window's
//! project. VS Code itself writes it, as a log of changes to one JSON object (`.jsonl`), or as that
//! object (`.json`) before version 1.109. Copilot adds what the model saw, in `result.metadata`.
//!
//! See `.scratch/aioptim/research/harness-store-copilot-vscode.md`. The sessions VS Code runs in the
//! Copilot CLI are in that harness's store.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::Value;

use super::common::{
    editor_users, entries, hunks, millis_at, patched, records, str_at, u64_at, uri_path,
    workspace_folder,
};
use super::events::Events;
use super::{Adapter, AdapterWarning, ReadFile, StoreFile};
use crate::model::{
    estimate_tokens, Call, Event, HarnessId, LineRange, Outcome, Replaced, Session, ToolCall,
    ToolKind, Usage,
};
use crate::Env;

pub(crate) struct CopilotVsCode;

impl Adapter for CopilotVsCode {
    fn harness(&self) -> HarnessId {
        HarnessId::Cpv
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        editor_users(env, &["Code", "Code - Insiders", "VSCodium"])
            .iter()
            .flat_map(|user| {
                [
                    user.join("workspaceStorage"),
                    // Windows without a folder, and sessions that move to another window.
                    user.join("globalStorage/emptyWindowChatSessions"),
                    user.join("globalStorage/transferredChatSessions"),
                ]
            })
            .collect()
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        let mut files = vec![];
        for store in self.stores(env) {
            if store.ends_with("workspaceStorage") {
                for window in entries(&store) {
                    let about = window.join("workspace.json");
                    let sessions = entries(&window.join("chatSessions")).into_iter();
                    files.extend(sessions.map(|f| StoreFile::file(f).with(vec![about.clone()])));
                }
            } else {
                files.extend(entries(&store).into_iter().map(StoreFile::file));
            }
        }
        files.retain(|f| match f.path.extension().and_then(|e| e.to_str()) {
            Some("jsonl") => true,
            // VS Code leaves the old file beside the new one.
            Some("json") => !f.path.with_extension("jsonl").is_file(),
            _ => false,
        });
        files
    }

    fn read(&self, file: &StoreFile, _: &Path, _: Option<&HashSet<&str>>) -> ReadFile {
        let bytes = match fs::read(&file.path) {
            Ok(bytes) => bytes,
            Err(e) => return ReadFile::unreadable(&file.path, e.to_string()),
        };
        let mut out = ReadFile::default();
        let mut state = Value::Null;
        if file.path.extension().is_some_and(|e| e == "jsonl") {
            let text = String::from_utf8_lossy(&bytes);
            out.warnings
                .extend(records(&text, |v| replay(&mut state, v)));
        } else {
            match serde_json::from_slice(&bytes) {
                Ok(v) => state = v,
                Err(e) => return ReadFile::unreadable(&file.path, e.to_string()),
            }
        }
        if state.get("requests").is_some_and(Value::is_array) {
            out.sessions = sessions(&state, &file.path);
        } else if out.warnings.is_empty() {
            let what = "no requests".to_owned();
            out.warnings.push(AdapterWarning::UnknownFormat { what });
        }
        out
    }
}

/// Applies one line of the log: the whole object, a value set, an array extended (cut to `i`
/// first), or a value deleted.
fn replay(state: &mut Value, entry: &Value) {
    let value = entry.get("v");
    let path = entry.get("k").and_then(Value::as_array);
    match (entry.get("kind").and_then(Value::as_u64), path) {
        (Some(0), _) => *state = value.cloned().unwrap_or_default(),
        (Some(1), Some(path)) => {
            if let Some(slot) = slot(state, path) {
                *slot = value.cloned().unwrap_or_default();
            }
        }
        (Some(2), Some(path)) => {
            let Some(slot) = slot(state, path) else {
                return;
            };
            if !slot.is_array() {
                *slot = Value::Array(vec![]);
            }
            if let Some(list) = slot.as_array_mut() {
                if let Some(at) = entry.get("i").and_then(Value::as_u64) {
                    list.truncate(at as usize);
                }
                list.extend(
                    value
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .cloned(),
                );
            }
        }
        (Some(3), Some(path)) => {
            if let Some(slot) = slot(state, path) {
                *slot = Value::Null;
            }
        }
        _ => {}
    }
}

/// The value at a path. The last key can be new.
fn slot<'a>(state: &'a mut Value, path: &[Value]) -> Option<&'a mut Value> {
    let mut at = state;
    for key in path {
        at = match (at, key) {
            (Value::Object(map), Value::String(key)) => {
                map.entry(key.clone()).or_insert(Value::Null)
            }
            (Value::Array(list), Value::Number(n)) => {
                let n = n.as_u64()? as usize;
                if n == list.len() {
                    list.push(Value::Null);
                }
                list.get_mut(n)?
            }
            _ => return None,
        };
    }
    Some(at)
}

fn array<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v.get(key).and_then(Value::as_array).into_iter().flatten()
}

/// The session, and one for each subagent it started.
fn sessions(state: &Value, path: &Path) -> Vec<Session> {
    let own = str_at(state, "sessionId").map(str::to_owned);
    let Some(id) = own.or_else(|| Some(path.file_stem()?.to_str()?.to_owned())) else {
        return vec![];
    };
    // `…/<window>/chatSessions/<session>`
    let window = path.parent().and_then(Path::parent);
    let project = str_at(state, "workingDirectory")
        .and_then(uri_path)
        .or_else(|| workspace_folder(window?));
    let title = str_at(state, "customTitle").or(str_at(state, "computedTitle"));
    let mut reader = Reader {
        chosen: state
            .pointer("/inputState/selectedModel/identifier")
            .and_then(Value::as_str)
            .map(model)
            .unwrap_or_default(),
        project,
        ..Reader::default()
    };
    reader.events.seen(millis_at(state, "creationDate"));
    for request in array(state, "requests") {
        reader.request(request);
    }
    let Reader {
        events,
        project,
        subagents,
        ..
    } = reader;
    let title = title.filter(|t| !t.is_empty()).map(str::to_owned);
    let main = events.session(HarnessId::Cpv, id.clone(), project.clone(), title, None);
    let mut out = Vec::from_iter(main);
    if out.is_empty() {
        return out;
    }
    for (name, sub) in subagents {
        let own = format!("{id}/{name}");
        let project = project.clone();
        let parent = Some(id.clone());
        let session = sub
            .events
            .session(HarnessId::Cpv, own, project, sub.title, parent);
        out.extend(session.map(|session| Session {
            subagent: sub.kind,
            returned_tokens: sub.returned,
            ..session
        }));
    }
    out
}

#[derive(Default)]
struct Reader {
    events: Events,
    project: Option<PathBuf>,
    /// The model picked last, for requests that don't name one.
    chosen: String,
    /// By the id of the tool that started it.
    subagents: BTreeMap<String, Subagent>,
}

#[derive(Default)]
struct Subagent {
    events: Events,
    kind: Option<String>,
    title: Option<String>,
    returned: Option<u64>,
}

impl Reader {
    /// A prompt, and everything until its answer.
    fn request(&mut self, r: &Value) {
        let ts = millis_at(r, "timestamp");
        self.events.seen(ts);
        let message = r.get("message").unwrap_or(&Value::Null);
        let text = message.as_str().or(str_at(message, "text"));
        let is = |key: &str| r.get(key).is_some_and(|v| !v.is_null() && v != false);
        // VS Code sends some itself, such as the end of a command, or a button the user clicked.
        if is("isSystemInitiated") || is("requestSource") || is("confirmation") {
            self.events.list.push(Event::Prompt { ts, text: None });
        } else {
            self.events.prompt(text.unwrap_or_default(), ts);
        }

        let about = r.pointer("/result/metadata").unwrap_or(&Value::Null);
        let resolved = str_at(about, "resolvedModel");
        let picked = str_at(r, "modelId").map(model).filter(|m| m != "auto");
        let named = picked.or_else(|| resolved.map(model));
        let named = named.unwrap_or_else(|| self.chosen.clone());

        let parts: Vec<&Value> = array(r, "response")
            .filter(|p| str_at(p, "kind") == Some("toolInvocationSerialized"))
            .collect();
        let rounds: Vec<&Value> = array(about, "toolCallRounds").collect();
        if rounds.is_empty() {
            self.shown(r, &parts, &named, ts);
        } else {
            self.rounds(about, &rounds, &parts, &named, ts);
        }
        for part in &parts {
            self.subagent(part, ts);
        }

        let failed = r.pointer("/result/errorDetails").unwrap_or(&Value::Null);
        let ended = ts.map(|ts| ts + TimeDelta::milliseconds(u64_at(r, "elapsedMs") as i64));
        self.events.seen(ended);
        let limit = |key: &str| failed.get(key).and_then(Value::as_bool) == Some(true);
        if limit("isQuotaExceeded") || limit("isRateLimited") {
            self.events.list.push(Event::LimitReached { ts: ended });
        }
        self.events.list.extend(totals(r, about, &named));
    }

    /// The calls as Copilot sends them to the model again: `toolCallRounds` has one per call.
    fn rounds(
        &mut self,
        about: &Value,
        rounds: &[&Value],
        parts: &[&Value],
        named: &str,
        ts: Option<DateTime<Utc>>,
    ) {
        let old = about.get("summary").filter(|s| s.is_object());
        let summaries = array(about, "summaries").chain(old);
        let mut summarized: HashSet<&str> = summaries
            .filter_map(|s| str_at(s, "toolCallRoundId"))
            .collect();
        let here: HashSet<&str> = rounds.iter().filter_map(|r| str_at(r, "id")).collect();
        // Up to a round of an earlier request.
        if summarized.iter().any(|id| !here.contains(id)) {
            self.events.compaction(ts);
        }
        for round in rounds {
            let at = millis_at(round, "timestamp").or(ts);
            self.events.seen(at);
            // The provider can also make the summary, before it answers.
            if round.get("compaction").is_some_and(|c| c.is_object()) {
                self.events.compaction(at);
            }
            let id = str_at(round, "id");
            self.events.call(Call {
                id: id.map(|id| format!("cpv {id}")),
                ts: at,
                model: named.to_owned(),
                usage: None,
            });
            let mut asked = vec![];
            for call in array(round, "toolCalls") {
                let Some(id) = str_at(call, "id") else {
                    continue;
                };
                let args = str_at(call, "arguments").unwrap_or_default();
                let args: Value = serde_json::from_str(args).unwrap_or_default();
                let name = str_at(call, "name").unwrap_or("tool");
                let mut tool = tool(name, &args, self.project.as_deref());
                tool.started = at;
                self.events.ask(Some(id), tool);
                asked.push(id);
            }
            for id in asked {
                let result = about.get("toolCallResults").and_then(|r| r.get(id));
                // VS Code knows the call without what Copilot adds to its id.
                let known = id.split("__vscode").next();
                let part = parts.iter().find(|p| str_at(p, "toolCallId") == known);
                let alone = self.events.alone(id);
                if let Some(tool) = self.events.tool(id) {
                    let text = result.map(result_text);
                    finish(tool, text.as_deref(), part.copied(), alone);
                    let ended = tool.ended;
                    self.events.seen(ended);
                }
            }
            if id.is_some_and(|id| summarized.remove(id)) {
                self.events.compaction(at);
            }
        }
    }

    /// A request without what the model saw: it was stopped, or an older Copilot answered. What VS
    /// Code showed is left, which doesn't say how many calls it took or what the tools were given.
    fn shown(&mut self, r: &Value, parts: &[&Value], named: &str, ts: Option<DateTime<Utc>>) {
        if array(r, "response").next().is_none() {
            return;
        }
        let answered = millis_at(r, "responseTimestamp").or(ts);
        self.events.seen(answered);
        self.events.call(Call {
            id: str_at(r, "responseId").map(|id| format!("cpv {id}")),
            ts: answered,
            model: named.to_owned(),
            usage: None,
        });
        let own = |p: &&&Value| str_at(p, "subAgentInvocationId").is_none();
        for part in parts.iter().filter(own) {
            shown_tool(&mut self.events, part, answered);
        }
    }

    /// The tool that starts a subagent, or one a subagent ran. VS Code keeps no more of a subagent
    /// than what it shows.
    fn subagent(&mut self, part: &Value, ts: Option<DateTime<Utc>>) {
        let data = part.get("toolSpecificData").unwrap_or(&Value::Null);
        let started = millis_at(part, "startedAt").or(ts);
        if let Some(of) = str_at(part, "subAgentInvocationId") {
            let sub = self.subagents.entry(of.to_owned()).or_default();
            if sub.events.list.is_empty() {
                sub.events.call(subagent_call(of, started, String::new()));
            }
            shown_tool(&mut sub.events, part, started);
        } else if str_at(data, "kind") == Some("subagent") {
            let Some(id) = str_at(part, "toolCallId") else {
                return;
            };
            let sub = self.subagents.entry(id.to_owned()).or_default();
            let name = str_at(data, "modelId").map(model).unwrap_or_default();
            match sub.events.list.first_mut() {
                Some(Event::Call(call)) => call.model = name,
                _ => sub.events.call(subagent_call(id, started, name)),
            }
            sub.events.seen(started);
            sub.events.seen(millis_at(part, "completedAt"));
            sub.kind = str_at(data, "agentName").map(str::to_owned);
            sub.title = str_at(data, "description").map(str::to_owned);
            sub.returned = str_at(data, "result").map(estimate_tokens);
        }
    }
}

fn subagent_call(id: &str, ts: Option<DateTime<Utc>>, model: String) -> Call {
    Call {
        id: Some(format!("cpv {id}")),
        ts,
        model,
        usage: None,
    }
}

/// A tool of which only what VS Code showed is left.
fn shown_tool(events: &mut Events, part: &Value, ts: Option<DateTime<Utc>>) {
    let name = str_at(part, "toolId").unwrap_or("tool");
    let mut tool = tool(name, &Value::Null, None);
    tool.started = ts;
    finish(&mut tool, None, Some(part), false);
    events.seen(tool.started);
    events.seen(tool.ended);
    events.ask(str_at(part, "toolCallId"), tool);
}

/// The tokens of one request. `modelTotals` sums its calls for each model, and only some versions
/// have it. Else the output is the sum of its calls, but the input is that of the last call alone, so
/// a request with several calls used more. Nothing then says how much was cached. No call gets these
/// numbers, or a rule would take cached input for a lost cache.
fn totals(r: &Value, about: &Value, named: &str) -> Vec<Event> {
    let mut out: Vec<Event> = array(r, "modelTotals")
        .map(|t| {
            let (input, cached) = (u64_at(t, "inputTokens"), u64_at(t, "cachedTokens"));
            Event::Total {
                model: str_at(t, "model").map(model).unwrap_or_default(),
                usage: Usage {
                    // Some providers count the cached ones apart.
                    input: input.checked_sub(cached).unwrap_or(input),
                    cache_read: cached,
                    output: u64_at(t, "outputTokens"),
                    ..Usage::default()
                },
            }
        })
        .collect();
    if out.is_empty() {
        let first = |keys: [u64; 2]| keys.into_iter().find(|n| *n > 0).unwrap_or(0);
        out.push(Event::Total {
            model: named.to_owned(),
            usage: Usage {
                input: first([u64_at(r, "promptTokens"), u64_at(about, "promptTokens")]),
                output: first([u64_at(r, "completionTokens"), u64_at(about, "outputTokens")]),
                ..Usage::default()
            },
        });
    }
    out.retain(|t| !matches!(t, Event::Total { usage, .. } if *usage == Usage::default()));
    out
}

/// `copilot/claude-opus-4.6` is `claude-opus-4-6` to its maker.
fn model(name: &str) -> String {
    let name = name.rsplit('/').next().unwrap_or(name);
    match name.starts_with("claude-") {
        true => name.replace('.', "-"),
        false => name.to_owned(),
    }
}

/// The text of a tool's result: plain, or a tree of what Copilot rendered.
fn result_text(result: &Value) -> String {
    fn collect(node: &Value, out: &mut String) {
        if let Some(text) = str_at(node, "text") {
            let new_line = node.get("lineBreakBefore");
            if !out.is_empty() && new_line.is_some_and(|b| *b == true || b.as_u64() > Some(0)) {
                out.push('\n');
            }
            out.push_str(text);
        }
        for child in array(node, "children") {
            collect(child, out);
        }
    }
    let mut out = String::new();
    for value in array(result, "content").filter_map(|part| part.get("value")) {
        if !out.is_empty() {
            out.push('\n');
        }
        match value {
            Value::String(text) => out.push_str(text),
            tree => collect(tree.get("node").unwrap_or(tree), &mut out),
        }
    }
    out
}

/// A tool by the name the model calls it, or by the one VS Code has for it in older sessions.
fn tool(name: &str, args: &Value, cwd: Option<&Path>) -> ToolCall {
    let kind = match name {
        "read_file" | "copilot_readFile" => ToolKind::Read,
        "grep_search"
        | "file_search"
        | "semantic_search"
        | "list_dir"
        | "test_search"
        | "search_workspace_symbols"
        | "vscode_listCodeUsages"
        | "copilot_findTextInFiles"
        | "copilot_findFiles"
        | "copilot_searchCodebase"
        | "copilot_listDirectory"
        | "copilot_findTestFiles"
        | "copilot_searchWorkspaceSymbols" => ToolKind::Search,
        "replace_string_in_file"
        | "multi_replace_string_in_file"
        | "insert_edit_into_file"
        | "create_file"
        | "apply_patch"
        | "edit_notebook_file"
        | "copilot_replaceString"
        | "copilot_multiReplaceString"
        | "copilot_insertEdit"
        | "copilot_createFile"
        | "copilot_applyPatch"
        | "copilot_editNotebook" => ToolKind::Edit,
        "run_in_terminal" => ToolKind::Shell,
        "runSubagent" | "search_subagent" | "explore_subagent" | "execution_subagent" => {
            ToolKind::Subagent
        }
        n if n.starts_with("mcp_") => ToolKind::Mcp,
        _ => ToolKind::Other,
    };
    let mut tool = ToolCall::new(name, kind);
    tool.about(str_at(args, "filePath"), cwd);
    match kind {
        ToolKind::Edit => edit(&mut tool, args, cwd),
        ToolKind::Shell => {
            tool.command = str_at(args, "command").map(str::to_owned);
            tool.background = str_at(args, "mode") == Some("async")
                || args.get("isBackground").and_then(Value::as_bool) == Some(true);
        }
        ToolKind::Read => {
            let number = |key: &str| args.get(key).and_then(Value::as_u64);
            if let (Some(from), Some(to)) = (number("startLine"), number("endLine")) {
                tool.range = LineRange::Lines(from.min(to), from.max(to));
            } else if number("offset").or(number("limit")).is_some() {
                let from = number("offset").unwrap_or(1);
                let to = number("limit").map_or(u64::MAX, |n| from.saturating_add(n));
                tool.range = LineRange::Lines(from, to);
            }
        }
        _ => {}
    }
    tool
}

fn edit(tool: &mut ToolCall, args: &Value, cwd: Option<&Path>) {
    let several: Vec<&Value> = array(args, "replacements").collect();
    for one in several.iter().copied().chain([args]) {
        if let (Some(old), Some(new)) = (str_at(one, "oldString"), str_at(one, "newString")) {
            tool.replaced.push(Replaced::new(old, new));
        }
    }
    let patch = str_at(args, "input").unwrap_or_default();
    tool.replaced.extend(hunks(patch));
    let files = several.iter().filter_map(|one| str_at(one, "filePath"));
    let mut files = files.chain(patched(patch));
    if tool.file.is_none() {
        let first = files.next();
        tool.about(first, cwd);
    }
}

/// How a tool went: from the text the model got, and from what VS Code shows of it.
fn finish(tool: &mut ToolCall, text: Option<&str>, part: Option<&Value>, alone: bool) {
    let part = part.unwrap_or(&Value::Null);
    let data = part.get("toolSpecificData").unwrap_or(&Value::Null);
    let printed = data.pointer("/terminalCommandOutput/text");
    let printed = printed.and_then(Value::as_str);
    if tool.kind == ToolKind::Shell && tool.command.is_none() {
        let line = data.get("commandLine").unwrap_or(data);
        let command = str_at(line, "original").or(str_at(data, "command"));
        tool.command = command.map(str::to_owned);
        tool.background = data.get("isBackground").and_then(Value::as_bool) == Some(true);
    }
    let details = part.get("resultDetails").unwrap_or(&Value::Null);
    let shown = text.or(printed).map(str::to_owned).unwrap_or_else(|| {
        let outputs = array(details, "output").filter_map(|o| str_at(o, "value"));
        outputs.collect::<Vec<_>>().join("\n")
    });

    let state = data.get("terminalCommandState").unwrap_or(&Value::Null);
    // VS Code writes -1 when a command was stopped.
    let exit = state.get("exitCode").and_then(Value::as_i64);
    let exit = exit.filter(|code| *code != -1);
    let confirmed = part.pointer("/isConfirmed/type").and_then(Value::as_u64);
    let refused = matches!(confirmed, Some(0 | 5)) // denied, skipped
        || part.get("isConfirmed").and_then(Value::as_bool) == Some(false)
        || shown == "The user cancelled the tool call.";
    let error = part
        .get("resultError")
        .is_some_and(|e| !e.is_null() && *e != false)
        || details.get("isError").and_then(Value::as_bool) == Some(true)
        || shown.starts_with("ERROR while calling tool:");
    let outcome = match exit {
        _ if refused => Outcome::Rejected,
        _ if error => Outcome::Failed,
        Some(code) if code != 0 => Outcome::Failed,
        _ if text.is_none() && part.is_null() => Outcome::Unknown,
        _ => Outcome::Ok,
    };
    tool.answered(&shown, outcome, None);
    if outcome == Outcome::Failed {
        tool.error = printed.or(Some(&shown)).map(str::to_owned);
    }

    let asked = millis_at(part, "startedAt");
    let by_user = confirmed == Some(4);
    if let Some(done) = millis_at(part, "completedAt") {
        tool.ended = Some(done);
        // With the user's answer in between, only a command says when it really ran.
        tool.started = asked.filter(|_| !by_user);
    }
    if let (Some(ran), Some(took)) = (
        millis_at(state, "timestamp"),
        state.get("duration").and_then(Value::as_f64),
    ) {
        tool.started = Some(ran);
        tool.ended = Some(ran + TimeDelta::milliseconds(took as i64));
        // With others, the wait may be for them.
        let waited = asked.filter(|_| by_user && alone).map(|asked| ran - asked);
        tool.waited_ms = waited.map(|w| w.num_milliseconds().max(0) as u64);
    }
    if tool.kind == ToolKind::Read {
        if let Some((range, total)) = lines_shown(&shown) {
            (tool.range, tool.total_lines) = (range, Some(total));
        }
    }
}

/// `File: `a.rs`. Lines 1 to 200 (900 lines total):` starts a read of a part of a file.
fn lines_shown(text: &str) -> Option<(LineRange, u64)> {
    let first = text.strip_prefix("File: ")?.lines().next()?;
    let (_, lines) = first.rsplit_once(". Lines ")?;
    let (from, rest) = lines.split_once(" to ")?;
    let (to, rest) = rest.split_once(" (")?;
    let (total, _) = rest.split_once(" lines total")?;
    let range = LineRange::Lines(from.parse().ok()?, to.parse().ok()?);
    Some((range, total.parse().ok()?))
}
