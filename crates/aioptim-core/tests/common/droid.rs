//! Writes Factory Droid sessions the way Droid does: see
//! `.scratch/aioptim/research/harness-store-factory-droid.md`. No real session is ever committed.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::{json, Value};

use super::transcript::{now, write};

pub const MODEL: &str = "glm-5.3";

pub struct Chat {
    pub id: String,
    pub clock: DateTime<Utc>,
    calls: u32,
    lines: Vec<Value>,
    /// What `<session>.settings.json` holds.
    pub settings: Value,
}

impl Chat {
    /// A session a day ago in the project folder `cwd`, opened by a prompt. Its tokens are worth
    /// 100,000 fresh ones at the prices of `Machine::price`.
    pub fn new(n: u32, cwd: &Path) -> Self {
        let id = format!("0d0a1b2c-0000-4000-8000-{n:012}");
        let mut c = Chat {
            clock: now() - Duration::days(1) + Duration::minutes(n.into()),
            calls: 0,
            lines: vec![
                json!({"type": "session_start", "id": id, "title": format!("please do {n}"),
                "owner": "me", "version": 2, "cwd": cwd}),
            ],
            settings: json!({"model": "auto", "tokenUsage": {"inputTokens": 40_000,
                "outputTokens": 2_000, "cacheCreationTokens": 10_000, "cacheReadTokens": 200_000,
                "thinkingTokens": 700, "factoryCredits": 9}}),
            id,
        };
        c.message(
            "user",
            json!([{"type": "text", "text": format!("please do {n}")}]),
            json!({}),
        );
        c
    }

    pub fn record(&mut self, record: Value) -> &mut Self {
        self.lines.push(record);
        self
    }

    pub fn message(&mut self, role: &str, content: Value, more: Value) -> &mut Self {
        let mut message = json!({"role": role, "content": content});
        for (k, v) in more.as_object().unwrap() {
            message[k] = v.clone();
        }
        self.lines.push(
            json!({"type": "message", "id": format!("{}-{}", self.id, self.lines.len()),
            "timestamp": self.clock.to_rfc3339_opts(SecondsFormat::Millis, true),
            "message": message}),
        );
        self
    }

    pub fn wait(&mut self, seconds: i64) -> &mut Self {
        self.clock += Duration::seconds(seconds);
        self
    }

    pub fn say(&mut self, model: &str) -> &mut Self {
        self.wait(5).message(
            "assistant",
            json!([{"type": "text", "text": "ok"}]),
            json!({"modelId": model}),
        )
    }

    /// A tool call, and its result `seconds` later.
    pub fn tool(
        &mut self,
        name: &str,
        input: Value,
        seconds: i64,
        text: &str,
        error: bool,
    ) -> &mut Self {
        self.calls += 1;
        let id = format!("call_{}", self.calls);
        self.wait(1).message(
            "assistant",
            json!([{"type": "tool_use", "id": id, "name": name, "input": input}]),
            json!({"modelId": MODEL}),
        );
        self.wait(seconds).message(
            "user",
            json!([{"type": "tool_result", "tool_use_id": id, "content": text, "is_error": error}]),
            json!({}),
        )
    }

    pub fn read(&mut self, input: Value, text: &str) -> &mut Self {
        self.tool("Read", input, 1, text, false)
    }

    pub fn shell(&mut self, command: &str, exit: i32, seconds: i64, output: &str) -> &mut Self {
        self.tool(
            "Execute",
            json!({"command": command, "riskLevel": "low"}),
            seconds,
            &format!("{output}\n\n[Process exited with code {exit}]"),
            false,
        )
    }

    pub fn path(&self, home: &Path) -> PathBuf {
        home.join(".factory/sessions/shop")
            .join(format!("{}.jsonl", self.id))
    }

    pub fn text(&self) -> String {
        self.lines.iter().map(|l| format!("{l}\n")).collect()
    }

    pub fn save(&self, home: &Path) -> PathBuf {
        self.save_as(&self.path(home))
    }

    pub fn save_as(&self, path: &Path) -> PathBuf {
        write(path, &self.text());
        write(
            &path.with_extension("settings.json"),
            &self.settings.to_string(),
        );
        path.to_owned()
    }
}
