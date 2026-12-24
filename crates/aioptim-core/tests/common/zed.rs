//! Writes Zed's thread database: see `.scratch/aioptim/research/harness-store-zed.md`. No real
//! session is ever committed.

use std::path::{Path, PathBuf};

use chrono::{Duration, SecondsFormat};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use super::opencode::MODEL;
use super::transcript::now;

pub struct Thread {
    pub id: String,
    pub parent: Option<String>,
    pub messages: Vec<Value>,
    pub version: &'static str,
    /// `(fresh input, output, cache read, cache write)` of every call together.
    pub tokens: (u64, u64, u64, u64),
    folder: PathBuf,
}

impl Thread {
    /// A thread a day ago in `folder`, opened by a prompt.
    pub fn new(id: &str, folder: &Path) -> Self {
        Thread {
            id: id.to_owned(),
            parent: None,
            messages: vec![json!({"User": {"id": "u1", "content": [{"Text": "please"}]}})],
            version: "0.3.0",
            tokens: (0, 0, 0, 0),
            folder: folder.to_owned(),
        }
    }

    fn agent(&mut self, content: Value, results: Value) -> &mut Self {
        self.messages
            .push(json!({"Agent": {"content": content, "tool_results": results}}));
        self
    }

    pub fn calls(&mut self, n: usize) -> &mut Self {
        for _ in 0..n {
            self.agent(json!([{"Text": "ok"}]), json!({}));
        }
        self
    }

    /// A tool with its result.
    pub fn tool(&mut self, name: &str, input: Value, error: bool, text: &str) -> &mut Self {
        let id = format!("toolu_{}", self.messages.len());
        let ask = json!([{"Text": "Let me see."}, {"ToolUse": {"id": id, "name": name,
            "raw_input": input.to_string(), "input": {"type": "json", "value": input},
            "is_input_complete": true, "thought_signature": null}}]);
        let result = json!({id.clone(): {"tool_use_id": id, "tool_name": name, "is_error": error,
            "content": [{"Text": text}], "output": null}});
        self.agent(ask, result)
    }

    pub fn read(&mut self, path: &str, text: &str) -> &mut Self {
        self.tool("read_file", json!({"path": path}), false, text)
    }

    /// `data_type` is `zstd`, or `json` as the first versions wrote it.
    pub fn save(&self, db: &Connection, data_type: &str) {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS threads (id TEXT PRIMARY KEY, summary TEXT NOT NULL,
                updated_at TEXT NOT NULL, data_type TEXT NOT NULL, data BLOB NOT NULL,
                parent_id TEXT, folder_paths TEXT, folder_paths_order TEXT, created_at TEXT);",
        )
        .unwrap();
        let time = (now() - Duration::days(1)).to_rfc3339_opts(SecondsFormat::Millis, true);
        let (input, output, read, write) = self.tokens;
        let thread = json!({"version": self.version, "title": format!("Talk {}", self.id),
            "updated_at": time, "messages": self.messages,
            "model": {"provider": "anthropic", "model": MODEL},
            "cumulative_token_usage": {"input_tokens": input, "output_tokens": output,
                "cache_creation_input_tokens": write, "cache_read_input_tokens": read}});
        let mut data = thread.to_string().into_bytes();
        if data_type == "zstd" {
            data = zstd::encode_all(&data[..], 3).unwrap();
        }
        // Zed sorts the folders, and keeps their order apart: this one was opened first.
        let other = self.folder.with_file_name("a-library");
        let folders = format!("{}\n{}", other.display(), self.folder.display());
        db.execute(
            "INSERT OR REPLACE INTO threads VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, '1,0', ?3)",
            params![
                self.id,
                format!("Talk {}", self.id),
                time,
                data_type,
                data,
                self.parent,
                folders
            ],
        )
        .unwrap();
    }
}

pub fn root(home: &Path) -> PathBuf {
    home.join(".local/share/zed/threads")
}

pub fn database(home: &Path) -> Connection {
    super::opencode::open(&root(home).join("threads.db"))
}
