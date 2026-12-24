//! Writes Vibe sessions the way Vibe does: see
//! `.scratch/aioptim/research/harness-store-mistral-vibe.md`. No real session is ever committed.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};

use super::transcript::{now, write};

pub const MODEL: &str = "devstral-3";

pub struct Chat {
    pub id: String,
    pub clock: DateTime<Utc>,
    pub entries: Vec<Value>,
    pub meta: Value,
    /// The session in the state file.
    pub state: Value,
}

impl Chat {
    /// A session a day ago in the project folder `cwd`, opened by a prompt. Its tokens are worth
    /// 100,000 fresh ones at the prices of `Machine::price`.
    pub fn new(n: u32, cwd: &Path) -> Self {
        let id = format!("0f0a1b2c-0000-4000-8000-{n:012}");
        let mut c = Chat {
            clock: now() - Duration::days(1) + Duration::minutes(n.into()),
            entries: vec![],
            meta: json!({"session_id": id, "origin_directory": cwd,
                "environment": {"working_directory": "/elsewhere"},
                "config": {"active_model": "devstral", "model_name": MODEL}}),
            state: json!({"id": id, "rootSessionId": id, "parentSessionId": null, "title": null,
                "tokenUsage": {"inputTokens": 260_000, "cachedInputTokens": 200_000,
                    "outputTokens": 2_000, "totalTokens": 262_000}}),
            id,
        };
        let text = format!("please do {n}");
        c.entry(
            "message",
            json!({"role": "user", "content": [{"type": "text", "text": text}]}),
        );
        c
    }

    pub fn entry(&mut self, kind: &str, more: Value) -> &mut Self {
        let ms = self.clock.timestamp_millis();
        let mut e = json!({"type": kind, "id": format!("e{}", self.entries.len()),
            "sessionId": self.id, "turnId": "t1", "createdAt": ms, "updatedAt": ms,
            "generationStatus": "completed"});
        for (k, v) in more.as_object().unwrap() {
            e[k] = v.clone();
        }
        self.entries.push(e);
        self
    }

    pub fn wait(&mut self, seconds: i64) -> &mut Self {
        self.clock += Duration::seconds(seconds);
        self
    }

    pub fn say(&mut self) -> &mut Self {
        self.wait(1).entry(
            "message",
            json!({"role": "assistant", "content": [{"type": "text", "text": "ok"}]}),
        )
    }

    /// A tool call that ended `seconds` after it started, with that `state`.
    pub fn tool(&mut self, name: &str, input: Value, seconds: i64, state: Value) -> &mut Self {
        let start = self.wait(1).clock.timestamp_millis();
        self.wait(seconds).entry(
            "effect",
            json!({"createdAt": start, "title": name,
            "detail": {"kind": "tool", "toolName": name, "input": input}, "state": state}),
        )
    }

    pub fn read(&mut self, input: Value, (from, lines): (u64, u64), text: &str) -> &mut Self {
        self.tool(
            "file_system.read_file",
            input.clone(),
            1,
            json!({"status": "completed",
            "output": {"type": "success", "content": [{"type": "text", "text": text}],
                "structured_content": {"path": input["path"], "content": text, "offset": from,
                    "lines_read": lines, "was_truncated": false}}}),
        )
    }

    pub fn shell(&mut self, command: &str, exit: i32, seconds: i64, err: &str) -> &mut Self {
        self.tool(
            "file_system.bash",
            json!({"command": command}),
            seconds,
            shell_state(exit, err),
        )
    }

    pub fn folder(&self, home: &Path) -> PathBuf {
        home.join(".vibe/logs/session/unified").join(&self.id)
    }

    /// Saves it with its history in two chunks.
    pub fn save(&self, home: &Path) -> PathBuf {
        let dir = self.folder(home);
        let (one, two) = self.entries.split_at(self.entries.len() / 2);
        let digests = ["a".repeat(64), "b".repeat(64)];
        for (digest, items) in digests.iter().zip([one, two]) {
            write(
                &dir.join(format!("chunks/{digest}.json")),
                &json!(items).to_string(),
            );
        }
        let generation = dir.join("generations/0000000000000007");
        write(
            &generation.join("manifest.json"),
            &json!({"manifest_version": 1,
            "projection_state": {"path": "projection-state.json", "chunks": digests}})
            .to_string(),
        );
        write(
            &generation.join("projection-state.json"),
            &json!({"snapshot":
            {"session": self.state, "history": {"entries": []}}})
            .to_string(),
        );
        write(&dir.join("meta.json"), &self.meta.to_string());
        self.point(home, json!({}));
        dir
    }

    /// Writes the file that names the generation.
    pub fn point(&self, home: &Path, more: Value) {
        let mut current = json!({"store_format": "mistral.vibe.unified-session-store/v1",
            "store_format_minor": 10, "session_id": self.id, "generation": "0000000000000007"});
        for (k, v) in more.as_object().unwrap() {
            current[k] = v.clone();
        }
        write(&self.folder(home).join("CURRENT"), &current.to_string());
    }
}

pub fn shell_state(exit: i32, err: &str) -> Value {
    json!({"status": "completed", "output": {"type": "success", "content": [],
        "structured_content": {"stdout": "", "stderr": err, "returncode": exit}}})
}
