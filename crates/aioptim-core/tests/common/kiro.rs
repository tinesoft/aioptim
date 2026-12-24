//! Writes Kiro sessions in each of its stores: see `.scratch/aioptim/research/harness-store-kiro.md`.
//! No real session is ever committed.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use super::transcript::{now, write};

pub const MODEL: &str = "claude-sonnet-5.6";

/// A session of version 3 of the command line, or of version 1 of the editor.
pub struct Chat {
    pub id: String,
    pub clock: DateTime<Utc>,
    folder: PathBuf,
    calls: u32,
    lines: Vec<Value>,
}

impl Chat {
    /// A session a day ago in `folder`, opened by a prompt.
    pub fn new(n: u32, folder: &Path) -> Self {
        let mut c = Chat {
            id: format!("sess_{n:016x}"),
            clock: now() - Duration::days(1) + Duration::minutes(n.into()),
            folder: folder.to_owned(),
            calls: 0,
            lines: vec![],
        };
        c.record(json!({"type": "user", "content": format!("please do {n}")}));
        c
    }

    pub fn record(&mut self, payload: Value) -> &mut Self {
        self.lines.push(
            json!({"id": format!("rec-{}", self.lines.len()), "payload": payload,
            "timestamp": self.clock.to_rfc3339_opts(SecondsFormat::Millis, true)}),
        );
        self
    }

    pub fn wait(&mut self, seconds: i64) -> &mut Self {
        self.clock += Duration::seconds(seconds);
        self
    }

    pub fn say(&mut self) -> &mut Self {
        self.wait(5)
            .record(json!({"type": "assistant", "content": "ok"}))
    }

    pub fn tool(&mut self, name: &str, args: Value, text: &str, success: bool) -> &mut Self {
        self.calls += 1;
        let id = format!("call_{}", self.calls);
        self.wait(1)
            .record(json!({"type": "tool_call", "toolName": name, "toolCallId": id, "args": args}));
        self.wait(1).record(
            json!({"type": "tool_result", "toolCallId": id, "content": text, "success": success}),
        )
    }

    pub fn dir(&self, home: &Path) -> PathBuf {
        home.join(".kiro/sessions/0a1b2c3d").join(&self.id)
    }

    fn text(&self) -> String {
        self.lines.iter().map(|l| format!("{l}\n")).collect()
    }

    pub fn save(&self, home: &Path) -> PathBuf {
        let path = self.dir(home).join("messages.jsonl");
        write(&path, &self.text());
        let about = json!({"id": self.id, "title": format!("Talk {}", self.id), "modelId": MODEL,
            "workspacePaths": [self.folder], "createdAt": self.clock, "lastModifiedAt": self.clock});
        write(&self.dir(home).join("session.json"), &about.to_string());
        path
    }

    /// Saves it as a subagent session of `parent`.
    pub fn save_under(&self, parent: &Chat, home: &Path) {
        let dir = parent.dir(home).join("sub-executions");
        write(&dir.join(format!("{}.jsonl", self.id)), &self.text());
    }
}

/// A session of version 2 of the command line, as it writes it to a file.
pub struct Classic {
    id: String,
    folder: PathBuf,
    calls: u32,
    lines: Vec<Value>,
}

impl Classic {
    pub fn new(id: &str, folder: &Path) -> Self {
        let mut c = Classic {
            id: id.to_owned(),
            folder: folder.to_owned(),
            calls: 0,
            lines: vec![],
        };
        let ts = (now() - Duration::days(1)).timestamp();
        c.record(
            "Prompt",
            json!({"message_id": "p", "meta": {"timestamp": ts},
                "content": [{"kind": "text", "data": format!("please do {id}")}]}),
        );
        c
    }

    pub fn record(&mut self, kind: &str, data: Value) -> &mut Self {
        self.lines
            .push(json!({"version": "v1", "kind": kind, "data": data}));
        self
    }

    /// How many tools it has run.
    pub fn count(&self) -> u32 {
        self.calls
    }

    pub fn tool(&mut self, name: &str, input: Value, result: Value, status: &str) -> &mut Self {
        self.calls += 1;
        let id = format!("tooluse_{}", self.calls);
        let message = format!("{}-{}", self.id, self.calls);
        self.record(
            "AssistantMessage",
            json!({"message_id": message, "content": [{"kind": "text", "data": ""},
                {"kind": "toolUse", "data": {"toolUseId": id, "name": name, "input": input}}]}),
        );
        self.record(
            "ToolResults",
            json!({"message_id": format!("r{id}"), "content": [{"kind": "toolResult",
                "data": {"toolUseId": id, "content": [result], "status": status}}]}),
        )
    }

    pub fn save(&self, home: &Path) {
        let at = home.join(".kiro/sessions/cli").join(&self.id);
        let text: String = self.lines.iter().map(|l| format!("{l}\n")).collect();
        write(&at.with_extension("jsonl"), &text);
        let ts = now() - Duration::days(1);
        let about = json!({"session_id": self.id, "cwd": self.folder, "title": null,
            "created_at": ts, "updated_at": ts + Duration::minutes(5),
            "session_state": {"rts_model_state": {"model_info": {"model_id": MODEL}}}});
        write(&at.with_extension("json"), &about.to_string());
    }
}

/// A session in the database of versions 1 and 2 of the command line.
pub struct Row {
    id: String,
    folder: PathBuf,
    clock: DateTime<Utc>,
    history: Vec<Value>,
    /// What the user's next message holds.
    next: Value,
}

impl Row {
    pub fn new(id: &str, folder: &Path) -> Self {
        Row {
            id: id.to_owned(),
            folder: folder.to_owned(),
            clock: now() - Duration::days(1),
            history: vec![],
            next: json!({"Prompt": {"prompt": format!("please do {id}")}}),
        }
    }

    fn turn(&mut self, assistant: Value, next: Value) -> &mut Self {
        let asked = self.clock;
        self.clock += Duration::seconds(5);
        let content = std::mem::replace(&mut self.next, next);
        self.history.push(json!({
            "user": {"additional_context": "", "env_context": {}, "content": content,
                "timestamp": asked},
            "assistant": assistant,
            "request_metadata": {"request_id": "r", "message_id": "m", "model_id": MODEL,
                "request_start_timestamp_ms": asked.timestamp_millis(),
                "stream_end_timestamp_ms": self.clock.timestamp_millis()}}));
        self.clock += Duration::seconds(1);
        self
    }

    pub fn tool(&mut self, name: &str, args: Value, result: Value, status: &str) -> &mut Self {
        let n = self.history.len();
        let (id, message) = (format!("tooluse_{n}"), format!("{}-{n}", self.id));
        self.turn(
            json!({"ToolUse": {"message_id": message, "content": "", "tool_uses": [
                {"id": id, "name": name, "orig_name": name, "args": args, "orig_args": args}]}}),
            json!({"ToolUseResults": {"tool_use_results": [
                {"tool_use_id": id, "content": [result], "status": status}]}}),
        )
    }

    pub fn say(&mut self) -> &mut Self {
        let message = format!("{}-{}", self.id, self.history.len());
        self.turn(
            json!({"Response": {"message_id": message, "content": "ok"}}),
            json!({"Prompt": {"prompt": "go on"}}),
        )
    }

    fn value(&self) -> String {
        json!({"conversation_id": self.id, "history": self.history}).to_string()
    }

    /// Saves it with its times, as version 2 does.
    pub fn save(&self, db: &Connection) {
        db.execute(
            "INSERT INTO conversations_v2 VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                self.folder.display().to_string(),
                self.id,
                self.value(),
                (now() - Duration::days(1)).timestamp_millis(),
                self.clock.timestamp_millis()
            ],
        )
        .unwrap();
    }

    /// Saves it as the only one of its folder, as version 1 does.
    pub fn save_v1(&self, db: &Connection) {
        db.execute(
            "INSERT INTO conversations VALUES (?1, ?2)",
            params![self.folder.display().to_string(), self.value()],
        )
        .unwrap();
    }
}

pub fn database(home: &Path) -> Connection {
    let dir = home.join(".local/share/kiro-cli");
    std::fs::create_dir_all(&dir).unwrap();
    let db = Connection::open(dir.join("data.sqlite3")).unwrap();
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS conversations (key TEXT PRIMARY KEY, value TEXT);
         CREATE TABLE IF NOT EXISTS conversations_v2 (key TEXT NOT NULL,
            conversation_id TEXT NOT NULL, value TEXT NOT NULL, created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL, PRIMARY KEY (key, conversation_id));",
    )
    .unwrap();
    db
}
