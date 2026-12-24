//! Writes Continue sessions the way Continue does: see
//! `.scratch/aioptim/research/harness-store-continue.md`. No real session is ever committed.

use std::fs::{self, File};
use std::path::{Path, PathBuf};

use chrono::Duration;
use serde_json::{json, Value};

use super::transcript::{now, write};

pub const MODEL: &str = "claude-sonnet-5-6";

pub struct Chat {
    pub id: String,
    calls: u32,
    /// The whole file.
    pub session: Value,
}

impl Chat {
    /// A session in the project folder `cwd`, opened by a prompt.
    pub fn new(n: u32, cwd: &str) -> Self {
        let id = format!("0e0a1b2c-0000-4000-8000-{n:012}");
        let mut c = Chat {
            calls: 0,
            session: json!({"sessionId": id, "title": "Untitled Session",
                "workspaceDirectory": cwd, "history": []}),
            id,
        };
        c.item(json!({"message": {"role": "user", "content": format!("please do {n}")}}));
        c
    }

    pub fn item(&mut self, mut item: Value) -> &mut Self {
        item["contextItems"] = json!([]);
        self.session["history"].as_array_mut().unwrap().push(item);
        self
    }

    /// A response: `(fresh, cached, cache writes, output)`.
    pub fn respond(&mut self, usage: (u64, u64, u64, u64), more: Value) -> &mut Self {
        let mut item = json!({"message": {"role": "assistant", "content": "ok",
            "usage": tokens(usage)}, "promptLogs": [{"modelTitle": MODEL}]});
        for (k, v) in more.as_object().unwrap() {
            item[k] = v.clone();
        }
        self.item(item)
    }

    pub fn calls(&mut self, n: usize) -> &mut Self {
        for _ in 0..n {
            self.respond((1_000, 9_000, 0, 100), json!({}));
        }
        self
    }

    /// `status` is `done`, `errored` or `canceled`.
    pub fn tool(&mut self, name: &str, args: Value, status: &str, output: Value) -> &mut Self {
        self.calls += 1;
        let state = json!({"toolCallId": format!("call_{}", self.calls), "status": status,
            "toolCall": {"id": "x", "type": "function",
                "function": {"name": name, "arguments": args.to_string()}},
            "parsedArgs": args, "output": [output]});
        self.respond((1_000, 9_000, 0, 100), json!({"toolCallStates": [state]}))
    }

    pub fn read(&mut self, args: Value, text: &str) -> &mut Self {
        self.tool("Read", args, "done", json!({"content": text}))
    }

    pub fn path(&self, home: &Path) -> PathBuf {
        home.join(".continue/sessions")
            .join(format!("{}.json", self.id))
    }

    /// Saves it as written a day ago, and created an hour before.
    pub fn save(&self, home: &Path) -> PathBuf {
        let path = self.path(home);
        write(&path, &serde_json::to_string_pretty(&self.session).unwrap());
        let written = now() - Duration::days(1);
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(written.into())
            .unwrap();
        let index = path.with_file_name("sessions.json");
        let mut all: Value =
            fs::read_to_string(&index).map_or(json!([]), |t| serde_json::from_str(&t).unwrap());
        let created = (written - Duration::hours(1))
            .timestamp_millis()
            .to_string();
        all.as_array_mut()
            .unwrap()
            .push(json!({"sessionId": self.id, "dateCreated": created}));
        write(&index, &all.to_string());
        path
    }
}

pub fn tokens((input, cached, written, output): (u64, u64, u64, u64)) -> Value {
    json!({"promptTokens": input, "completionTokens": output,
        "promptTokensDetails": {"cachedTokens": cached, "cacheWriteTokens": written}})
}
