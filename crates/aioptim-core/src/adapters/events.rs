//! What a session's events are collected in, for harnesses that write one record per message.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::common::{first_line, str_at};
use crate::model::{
    estimate_tokens, Call, Event, HarnessId, Outcome, Replaced, Session, SessionKey, ToolCall,
    ToolKind,
};

type Time = Option<DateTime<Utc>>;

#[derive(Default)]
pub(super) struct Events {
    pub list: Vec<Event>,
    /// Tool call id to its position in `list`.
    tools: HashMap<String, usize>,
    pub first_prompt: Option<String>,
    pub first_ts: Time,
    pub last_ts: Time,
}

impl Events {
    /// Something was recorded at `ts`.
    pub fn seen(&mut self, ts: Time) {
        if let Some(ts) = ts {
            self.first_ts = Some(self.first_ts.map_or(ts, |f| f.min(ts)));
            self.last_ts = self.last_ts.max(Some(ts));
        }
    }

    pub fn prompt(&mut self, text: &str, ts: Time) {
        if let Some(line) = first_line(text) {
            self.first_prompt.get_or_insert(line);
            let text = Some(text.to_owned());
            self.list.push(Event::Prompt { ts, text });
        }
    }

    pub fn call(&mut self, call: Call) {
        self.list.push(Event::Call(call));
    }

    pub fn compaction(&mut self, ts: Time) {
        if !matches!(self.list.last(), Some(Event::Compaction { .. })) {
            self.list.push(Event::Compaction { ts });
        }
    }

    /// The call whose tools and text are being recorded: none once a tool has answered, or the
    /// user wrote something.
    pub fn open_call(&mut self) -> Option<&mut Call> {
        for event in self.list.iter_mut().rev() {
            match event {
                Event::Call(call) => return Some(call),
                Event::Tool(tool) if tool.outcome == Outcome::Unknown => {}
                _ => return None,
            }
        }
        None
    }

    /// The model asked for a tool.
    pub fn ask(&mut self, id: Option<&str>, tool: ToolCall) {
        if let Some(id) = id {
            if self.tools.contains_key(id) {
                return;
            }
            self.tools.insert(id.to_owned(), self.list.len());
        }
        self.list.push(Event::Tool(tool));
    }

    pub fn tool(&mut self, id: &str) -> Option<&mut ToolCall> {
        match self.list.get_mut(*self.tools.get(id)?) {
            Some(Event::Tool(tool)) => Some(tool),
            _ => None,
        }
    }

    /// The model that every call names: none when no call names one, and empty when they name more
    /// than one, because nothing then says which used how much of a session's sum.
    pub fn only_model(&self) -> Option<String> {
        let mut only: Option<&str> = None;
        for event in &self.list {
            let Event::Call(call) = event else { continue };
            match only {
                _ if call.model.is_empty() => {}
                Some(model) if model != call.model => return Some(String::new()),
                _ => only = Some(&call.model),
            }
        }
        only.map(str::to_owned)
    }

    /// Whether the model asked for this tool and nothing else in one response.
    pub fn alone(&self, id: &str) -> bool {
        let is_tool = |at: usize| matches!(self.list.get(at), Some(Event::Tool(_)));
        let at = self.tools.get(id).copied();
        at.is_some_and(|at| at > 0 && !is_tool(at - 1) && !is_tool(at + 1))
    }

    /// The session, unless nothing in it has a time or the model was never called.
    pub fn session(
        mut self,
        harness: HarnessId,
        id: String,
        project: Option<PathBuf>,
        title: Option<String>,
        parent: Option<String>,
    ) -> Option<Session> {
        if !self.list.iter().any(|e| matches!(e, Event::Call(_))) {
            return None;
        }
        if parent.is_some() {
            // Another agent wrote them, not the user.
            for event in &mut self.list {
                if let Event::Prompt { text, .. } = event {
                    *text = None;
                }
            }
        }
        Some(Session {
            key: SessionKey { harness, id },
            project,
            title: title.or(self.first_prompt),
            started: self.first_ts?,
            updated: self.last_ts?,
            parent: parent.map(|id| SessionKey { harness, id }),
            subagent: None,
            returned_tokens: None,
            loaded: vec![],
            used: None,
            events: self.list,
        })
    }
}

impl ToolCall {
    /// The result the model saw: `text` and how it went.
    pub(super) fn answered(&mut self, text: &str, outcome: Outcome, ts: Time) {
        self.output_tokens = estimate_tokens(text);
        self.outcome = outcome;
        self.ended = ts.or(self.ended);
        self.error = (outcome == Outcome::Failed).then(|| text.to_owned());
        let nothing = ["No matches found", "No files found"];
        self.found_nothing =
            self.kind == ToolKind::Search && nothing.iter().any(|n| text.starts_with(n));
    }

    /// Notes what an edit replaces: one text, or several in `edits`.
    pub(super) fn replaces(&mut self, input: &Value) {
        if self.kind != ToolKind::Edit {
            return;
        }
        let several = input.get("edits").and_then(Value::as_array);
        for edit in several.into_iter().flatten().chain([input]) {
            let old = str_at(edit, "old_string").or(str_at(edit, "old_str"));
            let new = str_at(edit, "new_string").or(str_at(edit, "new_str"));
            if let (Some(old), Some(new)) = (old, new) {
                self.replaced.push(Replaced::new(old, new));
            }
        }
    }

    /// Notes the file a read or an edit is about, relative to the session's folder.
    pub(super) fn about(&mut self, file: Option<&str>, cwd: Option<&Path>) {
        if matches!(self.kind, ToolKind::Read | ToolKind::Edit) {
            self.file = file.map(|f| cwd.map_or_else(|| f.into(), |cwd| cwd.join(f)));
        }
    }
}
