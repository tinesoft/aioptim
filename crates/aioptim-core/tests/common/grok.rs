//! Writes Grok Build sessions the way it does: see
//! `.scratch/aioptim/research/harness-store-grok-build.md`. No real session is ever committed.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::{json, Value};

use super::transcript::{now, write};

pub const MODEL: &str = "grok-4.7";

pub struct Chat {
    pub id: String,
    pub clock: DateTime<Utc>,
    folder: PathBuf,
    calls: u32,
    pub updates: Vec<Value>,
    pub events: Vec<Value>,
    pub summary: Value,
    /// One entry of `usage.json` for each turn.
    pub turns: Vec<Value>,
}

impl Chat {
    /// A session a day ago in `folder`, opened by a prompt.
    pub fn new(n: u32, folder: &Path) -> Self {
        let id = format!("01999999-0000-7000-8000-{n:012}");
        let clock = now() - Duration::days(1) + Duration::minutes(n.into());
        let mut c = Chat {
            summary: json!({"info": {"id": id, "cwd": folder}, "session_summary": "",
                "generated_title": format!("Talk {n}"), "created_at": clock, "updated_at": clock,
                "current_model_id": MODEL}),
            id,
            clock,
            folder: folder.to_owned(),
            calls: 0,
            updates: vec![],
            events: vec![],
            turns: vec![],
        };
        c.prompt(&format!("please do {n}"));
        c
    }

    pub fn wait_ms(&mut self, ms: i64) -> &mut Self {
        self.clock += Duration::milliseconds(ms);
        self
    }

    pub fn update(&mut self, kind: &str, update: Value) -> &mut Self {
        let mut update = update;
        update["sessionUpdate"] = json!(kind);
        let method = match kind {
            "auto_compact_completed" | "turn_completed" => "_x.ai/session/update",
            _ => "session/update",
        };
        self.updates.push(
            json!({"timestamp": self.clock.timestamp(), "method": method,
            "params": {"sessionId": self.id, "update": update,
                "_meta": {"agentTimestampMs": self.clock.timestamp_millis(),
                    "streamStartMs": self.calls}}}),
        );
        self
    }

    pub fn prompt(&mut self, text: &str) -> &mut Self {
        let index = self.updates.len();
        self.wait_ms(1000).update(
            "user_message_chunk",
            json!({"content": {"type": "text", "text": text},
                "_meta": {"modelId": MODEL, "promptIndex": index}}),
        )
    }

    /// The model begins a response.
    pub fn say(&mut self) -> &mut Self {
        self.calls += 1;
        self.wait_ms(5000).update(
            "agent_message_chunk",
            json!({"content": {"type": "text", "text": "ok"}}),
        )
    }

    pub fn event(&mut self, kind: &str, event: Value) -> &mut Self {
        let mut event = event;
        event["type"] = json!(kind);
        event["ts"] = json!(self.clock.to_rfc3339_opts(SecondsFormat::Millis, true));
        self.events.push(event);
        self
    }

    /// A tool, which waits for permission and then runs, both in milliseconds.
    pub fn tool_after(
        &mut self,
        (name, input): (&str, Value),
        (waited, ran): (i64, i64),
        output: Value,
    ) -> &mut Self {
        self.say();
        let id = format!("call_{}", self.calls);
        self.update(
            "tool_call",
            json!({"toolCallId": id, "title": name, "rawInput": input}),
        );
        if waited > 0 {
            self.event("permission_requested", json!({"tool_name": name}));
            self.wait_ms(waited).event(
                "permission_resolved",
                json!({"tool_name": name, "decision": "allow", "wait_ms": waited}),
            );
        }
        self.wait_ms(ran).event(
            "tool_completed",
            json!({"tool_name": name, "tool_call_id": id, "duration_ms": ran,
                "outcome": "success"}),
        );
        self.update(
            "tool_call_update",
            json!({"toolCallId": id, "status": "completed", "rawOutput": output}),
        )
    }

    pub fn tool(&mut self, name: &str, input: Value, output: Value) -> &mut Self {
        self.tool_after((name, input), (0, 1000), output)
    }

    /// Reads a file of 900 lines.
    pub fn read(&mut self, input: Value, text: &str) -> &mut Self {
        let output = json!({"type": "ReadFile", "FileContent": {"content": text,
            "offset": input["offset"], "limit": input["limit"], "total_lines": 900}});
        self.tool("read_file", input, output)
    }

    pub fn shell(&mut self, command: &str, exit: i32, text: &str) -> &mut Self {
        self.tool(
            "run_terminal_command",
            json!({"command": command}),
            json!({"type": "Bash", "command": command, "exit_code": exit,
                "output_for_prompt": text, "timed_out": false, "signal": null}),
        )
    }

    /// The turn ends: 60,000 fresh, 20,000 cached and 5,000 written to the cache, 2,000 out.
    pub fn end(&mut self, model: &str) -> &mut Self {
        let usage = json!({"inputTokens": 85_000, "outputTokens": 2000,
            "cachedReadTokens": 20_000, "cacheCreationTokens": 5000, "reasoningTokens": 700,
            "totalTokens": 87_000, "modelCalls": self.calls});
        let mut turn = usage.clone();
        turn["turnNumber"] = json!(self.turns.len());
        turn["endedAt"] = json!(self.clock);
        turn["primaryModelId"] = json!(model);
        turn["modelUsage"] = json!({ model: usage });
        self.turns.push(turn.clone());
        self.update("turn_completed", json!({"usage": turn}))
    }

    pub fn dir(&self, home: &Path) -> PathBuf {
        home.join(".grok/sessions/%2Fcode%2Fshop").join(&self.id)
    }

    pub fn save(&self, home: &Path) -> PathBuf {
        let dir = self.dir(home);
        let lines = |all: &[Value]| -> String { all.iter().map(|l| format!("{l}\n")).collect() };
        write(&dir.join("updates.jsonl"), &lines(&self.updates));
        write(&dir.join("events.jsonl"), &lines(&self.events));
        write(&dir.join("summary.json"), &self.summary.to_string());
        if !self.turns.is_empty() {
            let usage = json!({"sessionId": self.id, "updatedAt": self.clock, "turns": self.turns});
            write(&dir.join("usage.json"), &usage.to_string());
        }
        dir
    }

    /// A copy under another id, as a fork makes it.
    pub fn fork(&self, n: u32) -> Chat {
        let mut fork = Chat::new(n, &self.folder);
        fork.clock = self.clock + Duration::minutes(5);
        fork.updates = self.updates.clone();
        fork.events = self.events.clone();
        fork.turns = self.turns.clone();
        fork.calls = self.calls;
        fork.summary["session_kind"] = json!("fork");
        fork.summary["parent_session_id"] = json!(self.id);
        fork.summary["forked_at"] = json!(fork.clock);
        fork
    }
}
