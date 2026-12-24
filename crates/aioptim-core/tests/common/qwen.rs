//! Writes Qwen Code transcripts the way Qwen Code does: see
//! `.scratch/aioptim/research/harness-store-qwen-code.md`. No real session is ever committed.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::{json, Value};

use super::transcript::{now, write};

pub const MODEL: &str = "qwen4-coder-plus";

pub struct Chat {
    pub id: String,
    cwd: PathBuf,
    pub clock: DateTime<Utc>,
    calls: u32,
    lines: Vec<Value>,
}

impl Chat {
    /// A session a day ago in the project folder `cwd`, opened by a prompt.
    pub fn new(n: u32, cwd: &Path) -> Self {
        let mut c = Chat {
            id: format!("0c0a1b2c-0000-4000-8000-{n:012}"),
            cwd: cwd.to_owned(),
            clock: now() - Duration::days(1) + Duration::minutes(n.into()),
            calls: 0,
            lines: vec![],
        };
        c.record(
            "user",
            json!({"provenance": "real_user",
            "message": {"role": "user", "parts": [{"text": format!("please do {n}")}]}}),
        );
        c
    }

    pub fn record(&mut self, kind: &str, more: Value) -> &mut Self {
        let mut v = json!({"uuid": format!("{}-{}", self.id, self.lines.len()),
            "sessionId": self.id, "timestamp": stamp(self.clock), "type": kind, "cwd": self.cwd,
            "version": "0.31.1", "gitBranch": "main"});
        for (k, value) in more.as_object().unwrap() {
            v[k] = value.clone();
        }
        self.lines.push(v);
        self
    }

    pub fn wait(&mut self, seconds: i64) -> &mut Self {
        self.clock += Duration::seconds(seconds);
        self
    }

    /// One response: `(prompt with the cached tokens, cached, output, reasoning beside it)`.
    pub fn respond(
        &mut self,
        (prompt, cached, output, beside): (u64, u64, u64, u64),
        parts: Value,
    ) -> &mut Self {
        self.record(
            "assistant",
            json!({"provenance": "assistant_output", "model": MODEL,
            "message": {"role": "model", "parts": parts}, "usageMetadata": {
                "promptTokenCount": prompt, "cachedContentTokenCount": cached,
                "candidatesTokenCount": output, "thoughtsTokenCount": beside,
                "totalTokenCount": prompt + output + beside}}),
        )
    }

    pub fn calls(&mut self, n: usize) -> &mut Self {
        for _ in 0..n {
            self.wait(5)
                .respond((10_000, 9_000, 100, 0), json!([{"text": "ok"}]));
        }
        self
    }

    /// A tool call without its result, and its id.
    pub fn ask(&mut self, name: &str, args: Value) -> String {
        self.calls += 1;
        let id = format!("call_{}", self.calls);
        self.respond(
            (10_000, 9_000, 100, 0),
            json!([{"functionCall": {"id": id, "name": name, "args": args}}]),
        );
        id
    }

    /// `status` is `success`, `error` or `cancelled`.
    pub fn answer(&mut self, id: &str, status: &str, text: &str) -> &mut Self {
        let key = if status == "success" {
            "output"
        } else {
            "error"
        };
        self.record(
            "tool_result",
            json!({
            "message": {"role": "user", "parts": [
                {"functionResponse": {"id": id, "name": "x", "response": {key: text}}}]},
            "toolCallResult": {"callId": id, "status": status}}),
        )
    }

    pub fn read(&mut self, args: Value, text: &str) -> &mut Self {
        let id = self.ask("read_file", args);
        self.wait(1).answer(&id, "success", text)
    }

    pub fn shell(&mut self, command: &str, exit: i32, seconds: i64, output: &str) -> &mut Self {
        let id = self.ask("run_shell_command", json!({"command": command}));
        self.wait(seconds);
        let status = if exit == 0 { "success" } else { "error" };
        self.answer(&id, status, &shell_text(exit, output))
    }

    pub fn telemetry(&mut self, event: Value) -> &mut Self {
        self.record(
            "system",
            json!({"subtype": "ui_telemetry", "systemPayload": {"uiEvent": event}}),
        )
    }

    /// Takes the last record out of the transcript.
    pub fn pop(&mut self) -> Value {
        self.lines.pop().unwrap()
    }

    pub fn text(&self) -> String {
        self.lines.iter().map(|l| format!("{l}\n")).collect()
    }

    /// The folder of its project under `home`.
    pub fn folder(&self, home: &Path) -> PathBuf {
        home.join(".qwen/projects/shop")
    }

    pub fn path(&self, home: &Path) -> PathBuf {
        self.folder(home)
            .join("chats")
            .join(format!("{}.jsonl", self.id))
    }

    pub fn save(&self, home: &Path) -> PathBuf {
        let path = self.path(home);
        write(&path, &self.text());
        path
    }
}

/// What the model sees of a command.
pub fn shell_text(exit: i32, output: &str) -> String {
    format!(
        "Command: x\nDirectory: (root)\nOutput (stdout and stderr combined): {output}\n\
        Execution Error: (none)\nExit Code: {exit}\nSignal: (none)\nProcess Group PGID: 7"
    )
}

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}
