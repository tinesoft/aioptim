//! Writes the sessions of Cline's CLI and newer extension: see
//! `.scratch/aioptim/research/harness-store-cline.md`. No real session is ever committed.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::{json, Value};

use super::opencode::MODEL;
use super::transcript::{now, write};

pub struct Talk {
    pub id: String,
    cwd: PathBuf,
    start: DateTime<Utc>,
    clock: i64,
    tools: usize,
    pub metadata: Value,
    pub messages: Vec<Value>,
}

impl Talk {
    /// A session a day ago in `cwd`, opened by a prompt.
    pub fn new(id: &str, cwd: &Path) -> Self {
        let apart: i64 = id.bytes().map(i64::from).sum::<i64>() * 1007;
        let start = now() - Duration::days(1) + Duration::milliseconds(apart);
        let mut talk = Talk {
            id: id.to_owned(),
            cwd: cwd.to_owned(),
            start,
            clock: start.timestamp_millis(),
            tools: 0,
            metadata: json!({}),
            messages: vec![],
        };
        talk.message("user", json!("please"));
        talk
    }

    pub fn message(&mut self, role: &str, content: Value) -> &mut Value {
        let id = format!("msg_{}_{}", self.id, self.messages.len());
        self.messages
            .push(json!({"id": id, "role": role, "content": content, "ts": self.clock}));
        self.messages.last_mut().unwrap()
    }

    /// One response: `(fresh input, output, cache read, cache write)`.
    pub fn call(&mut self, tokens: (u64, u64, u64, u64)) -> &mut Self {
        self.respond(tokens, json!([{"type": "text", "text": "ok"}]))
    }

    pub fn calls(&mut self, n: usize) -> &mut Self {
        for _ in 0..n {
            self.call((0, 100, 10_000, 1000));
        }
        self
    }

    fn respond(
        &mut self,
        (fresh, output, read, write): (u64, u64, u64, u64),
        content: Value,
    ) -> &mut Self {
        self.clock += 5000;
        let message = self.message("assistant", content);
        message["modelInfo"] = json!({"id": MODEL, "provider": "anthropic"});
        message["metrics"] = json!({"inputTokens": fresh + read + write, "outputTokens": output,
            "cacheReadTokens": read, "cacheWriteTokens": write, "cost": 0.1});
        self
    }

    /// A tool with its result, `ms` later.
    pub fn tool(&mut self, name: &str, input: Value, ms: i64, content: Value) -> &mut Self {
        self.tools += 1;
        let id = format!("call_{}", self.tools);
        let ask = json!([{"type": "tool_use", "id": id, "name": name, "input": input}]);
        self.respond((0, 100, 10_000, 1000), ask);
        self.clock += ms;
        let error = content.get("error").is_some();
        let content = match content {
            Value::String(text) => text,
            other => other.to_string(),
        };
        self.message(
            "user",
            json!([{"type": "tool_result", "tool_use_id": id, "name": name,
                "content": content, "is_error": error}]),
        );
        self
    }

    pub fn read(&mut self, files: Value, texts: &[&str]) -> &mut Self {
        let results: Vec<Value> = texts
            .iter()
            .map(|t| json!({"query": "x", "result": t, "success": true}))
            .collect();
        self.tool("read_files", json!({"files": files}), 10, json!(results))
    }

    /// One command, `(line, exit code, milliseconds, output)`.
    pub fn run(&mut self, (line, exit, ms, output): (&str, i32, i64, &str)) -> &mut Self {
        let mut result = json!({"query": line, "result": output, "success": exit == 0});
        if exit != 0 {
            result["error"] = json!(format!("Command exited with code {exit}"));
        }
        self.tool(
            "run_commands",
            json!({"commands": [line]}),
            ms,
            json!([result]),
        )
    }

    /// `data` is Cline's data folder.
    pub fn save(&self, data: &Path) {
        let dir = data.join("sessions").join(&self.id);
        let time = |t: DateTime<Utc>| t.to_rfc3339_opts(SecondsFormat::Millis, true);
        let manifest = json!({"version": 1, "session_id": self.id, "started_at": time(self.start),
            "cwd": self.cwd, "workspace_root": self.cwd, "model": MODEL, "provider": "anthropic",
            "metadata": self.metadata});
        write(
            &dir.join(format!("{}.json", self.id)),
            &manifest.to_string(),
        );
        self.save_as(&dir.join(format!("{}.messages.json", self.id)));
    }

    /// Only the messages: a subagent has no manifest of its own.
    pub fn save_as(&self, path: &Path) {
        let all = json!({"version": 1, "updated_at": "", "messages": self.messages});
        write(path, &all.to_string());
    }
}
