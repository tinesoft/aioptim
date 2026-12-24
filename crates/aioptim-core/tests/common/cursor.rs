//! Writes Cursor's three stores: see `.scratch/aioptim/research/harness-store-cursor.md`. No real
//! session is ever committed.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use super::transcript::{now, write};

pub const MODEL: &str = "claude-opus-5-6";

fn a_day_ago() -> DateTime<Utc> {
    now() - Duration::days(1)
}

/// A chat of the editor, in its database.
pub struct Composer {
    pub id: String,
    /// What the chat's own record says.
    pub about: Value,
    pub bubbles: Vec<Value>,
    clock: DateTime<Utc>,
}

impl Composer {
    /// A chat a day ago in `folder`, opened by a prompt.
    pub fn new(id: &str, folder: &Path) -> Self {
        let clock = a_day_ago();
        let mut c = Composer {
            id: id.to_owned(),
            about: json!({"_v": 17, "composerId": id, "name": format!("Chat {id}"),
                "createdAt": clock.timestamp_millis(), "modelConfig": {"modelName": "default"},
                "workspaceIdentifier": {"id": "w1", "uri": {"fsPath": folder}}}),
            bubbles: vec![],
            clock,
        };
        c.prompt("please");
        c
    }

    pub fn bubble(&mut self, kind: u64, mut bubble: Value) -> &mut Self {
        self.clock += Duration::seconds(5);
        let id = format!("{}-{}", self.id, self.bubbles.len());
        bubble["type"] = json!(kind);
        bubble["bubbleId"] = json!(id);
        bubble["createdAt"] = json!(self.clock.to_rfc3339_opts(SecondsFormat::Millis, true));
        self.bubbles.push(bubble);
        self
    }

    pub fn prompt(&mut self, text: &str) -> &mut Self {
        self.bubble(1, json!({"text": text, "modelInfo": {"modelName": MODEL}}))
    }

    /// Text of the model, with the tokens older versions record.
    pub fn say(&mut self, input: u64, output: u64) -> &mut Self {
        let count = json!({"inputTokens": input, "outputTokens": output});
        self.bubble(2, json!({"text": "ok", "tokenCount": count}))
    }

    /// A tool; `data` adds to its record or replaces parts of it. What goes in and out is JSON in
    /// a string.
    pub fn tool(&mut self, name: &str, params: Value, result: Value, data: Value) -> &mut Self {
        let mut tool = json!({"name": name, "status": "completed", "rawArgs": "",
            "params": params.to_string(), "result": result.to_string()});
        for (key, value) in data.as_object().into_iter().flatten() {
            tool[key] = value.clone();
        }
        let count = json!({"inputTokens": 0, "outputTokens": 0});
        self.bubble(
            2,
            json!({"text": "", "toolFormerData": tool, "tokenCount": count}),
        )
    }

    pub fn read(&mut self, file: &Path, text: &str) -> &mut Self {
        let result = json!({"contents": text, "totalLinesInFile": 400});
        self.tool(
            "read_file_v2",
            json!({"targetFile": file}),
            result,
            json!({}),
        )
    }

    /// A command that ran for some seconds, after a wait for the user of a minute.
    pub fn shell(&mut self, command: &str, exit: i32, seconds: i64, output: &str) -> &mut Self {
        let ran = self.clock.timestamp_millis() + 65_000;
        let state = if exit == 0 { "success" } else { "error" };
        self.tool(
            "run_terminal_command_v2",
            json!({"command": command}),
            json!({"output": output, "exitCode": exit, "rejected": false}),
            json!({"additionalData": {"status": state, "startedAtMs": ran}}),
        );
        self.bubbles.last_mut().unwrap()["completedAtMs"] = json!(ran + seconds * 1000);
        self.clock += Duration::seconds(60 + seconds);
        self
    }

    /// With the list of its bubbles in the chat's record, or in rows of its own as since 3.26.
    pub fn save(&self, db: &Connection, split: bool) {
        let put = |key: String, value: String| {
            db.execute(
                "INSERT OR REPLACE INTO cursorDiskKV VALUES (?1, ?2)",
                params![key, value],
            )
            .unwrap();
        };
        let heads = self.bubbles.iter();
        let heads = heads.map(|b| json!({"bubbleId": b["bubbleId"], "type": b["type"]}));
        let heads = Value::Array(heads.collect());
        let mut about = self.about.clone();
        about["lastUpdatedAt"] = json!(self.clock.timestamp_millis());
        about["fullConversationHeadersOnly"] = json!([]);
        if split {
            let key = format!("composerConvHeaders:{}:000000", self.id);
            put(key, heads.to_string());
        } else {
            about["fullConversationHeadersOnly"] = heads;
        }
        put(format!("composerData:{}", self.id), about.to_string());
        for bubble in &self.bubbles {
            let id = bubble["bubbleId"].as_str().unwrap();
            put(format!("bubbleId:{}:{id}", self.id), bubble.to_string());
        }
    }
}

pub fn user(home: &Path) -> PathBuf {
    home.join(".config/Cursor/User")
}

pub fn database(home: &Path) -> Connection {
    let db = super::opencode::open(&user(home).join("globalStorage/state.vscdb"));
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB);
         CREATE TABLE IF NOT EXISTS cursorDiskKV (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB);",
    )
    .unwrap();
    db
}

/// A chat of the CLI, or of the app since its new name: the messages the model got.
pub struct Chat {
    pub id: String,
    pub messages: Vec<Value>,
    folder: PathBuf,
}

impl Chat {
    /// A chat a day ago in `folder`, opened by a prompt.
    pub fn new(id: &str, folder: &Path) -> Self {
        let mut c = Chat {
            id: id.to_owned(),
            messages: vec![
                json!({"role": "system", "content": "You are an agent."}),
                json!({"role": "user", "content": "<user_info>Never do this</user_info>"}),
            ],
            folder: folder.to_owned(),
        };
        c.prompt("please", 0);
        c
    }

    /// Typed some minutes after the chat began.
    pub fn prompt(&mut self, text: &str, minutes: i64) -> &mut Self {
        let time = a_day_ago() + Duration::minutes(minutes) - Duration::hours(7);
        let time = time.format("%A, %b %-d, %Y, %-I:%M %p (UTC-7)");
        let text = format!("<timestamp>{time}</timestamp>\n<user_query>\n{text}\n</user_query>");
        let request = format!("{}-{}", self.id, self.messages.len());
        self.messages.push(json!({"role": "user",
            "content": [{"type": "text", "text": text}],
            "providerOptions": {"cursor": {"requestId": request}}}));
        self
    }

    fn answer(&mut self, block: Value) -> &mut Self {
        let id = format!("{}-{}", self.id, self.messages.len());
        let thought = json!({"type": "reasoning", "text": "Hm.",
            "providerOptions": {"cursor": {"modelName": MODEL}}});
        self.messages
            .push(json!({"role": "assistant", "id": id, "content": [thought, block]}));
        self
    }

    pub fn say(&mut self) -> &mut Self {
        self.answer(json!({"type": "text", "text": "ok"}))
    }

    /// A tool with the text the model got, and what Cursor keeps about it.
    pub fn tool(&mut self, name: &str, args: Value, text: &str, about: Value) -> &mut Self {
        let id = format!("call-{}-{}", self.id, self.messages.len());
        self.answer(json!({"type": "tool-call", "toolCallId": id, "toolName": name, "args": args}));
        self.messages.push(json!({"role": "tool", "id": id,
            "content": [{"type": "tool-result", "toolCallId": id, "toolName": name, "result": text}],
            "providerOptions": {"cursor": {"highLevelToolCallResult": about}}}));
        self
    }

    pub fn read(&mut self, file: &Path, text: &str) -> &mut Self {
        let about = json!({"isError": false, "output": {"success": {"path": file, "content": text,
            "totalLines": 400, "readRange": {"startLine": 1, "endLine": 400}}}});
        self.tool("Read", json!({"path": file}), text, about)
    }

    pub fn shell(&mut self, command: &str, exit: i32, seconds: i64, output: &str) -> &mut Self {
        let result = json!({"command": command, "stdout": output, "exitCode": exit,
            "executionTime": seconds * 1000});
        let name = if exit == 0 { "success" } else { "failure" };
        let about = json!({"isError": false, "output": {name: result, "isBackground": false}});
        self.tool("Shell", json!({"command": command}), output, about)
    }

    fn row(&self, n: usize) -> (String, String) {
        let text = self.messages[n].to_string();
        // Named after its content, as Cursor does with a longer hash.
        (blake3::hash(text.as_bytes()).to_hex().to_string(), text)
    }

    pub fn save_cli(&self, home: &Path) -> PathBuf {
        let folder = home.join(".cursor/chats/0123abcd").join(&self.id);
        let db = super::opencode::open(&folder.join("store.db"));
        db.execute_batch(
            "CREATE TABLE blobs (id TEXT PRIMARY KEY, data BLOB);
             CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT);",
        )
        .unwrap();
        let started = a_day_ago().timestamp_millis();
        let head = json!({"agentId": self.id, "name": format!("Chat {}", self.id),
            "createdAt": started, "lastUsedModel": "default"});
        let head: String = head
            .to_string()
            .bytes()
            .map(|b| format!("{b:02x}"))
            .collect();
        db.execute("INSERT INTO meta VALUES ('0', ?1)", [head])
            .unwrap();
        for n in 0..self.messages.len() {
            let (id, text) = self.row(n);
            db.execute(
                "INSERT OR IGNORE INTO blobs VALUES (?1, ?2)",
                params![id, text.into_bytes()],
            )
            .unwrap();
            let tree = [&[0x0a, 0x20][..], &[n as u8; 32]].concat();
            db.execute(
                "INSERT INTO blobs VALUES (?1, ?2)",
                params![format!("t{n}"), tree],
            )
            .unwrap();
        }
        let meta = json!({"schemaVersion": 1, "createdAtMs": started, "cwd": self.folder});
        write(&folder.join("meta.json"), &meta.to_string());
        folder
    }

    pub fn save_app(&self, home: &Path) -> Connection {
        let folder = app(home).join("sessions").join(&self.id);
        let db = super::opencode::open(&folder.join("session.sqlite"));
        db.execute_batch(
            "CREATE TABLE ItemTable (key TEXT UNIQUE, value BLOB);
             CREATE TABLE cursorDiskKV (key TEXT UNIQUE, value BLOB);",
        )
        .unwrap();
        for n in 0..self.messages.len() {
            let (id, text) = self.row(n);
            let hash = blake3::Hash::from_hex(&id).unwrap();
            db.execute(
                "INSERT INTO cursorDiskKV VALUES (?1, ?2)",
                params![format!("agentHost:prompt:{n:012}"), hash.as_bytes()],
            )
            .unwrap();
            db.execute(
                "INSERT OR IGNORE INTO cursorDiskKV VALUES (?1, ?2)",
                params![format!("agentKv:blob:{id}"), text],
            )
            .unwrap();
        }
        let meta = json!({"sessionId": self.id, "title": format!("Chat {}", self.id),
            "createdAtMs": a_day_ago().timestamp_millis(), "workspacePaths": [self.folder]});
        write(&folder.join("meta.json"), &meta.to_string());
        db
    }
}

/// Where the app keeps its chats, and what it knows about them.
pub fn app(home: &Path) -> PathBuf {
    home.join(".grok/agent-host-daemon")
}
