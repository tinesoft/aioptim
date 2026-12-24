//! Writes goose stores: see `.scratch/aioptim/research/harness-store-goose.md`. No real session is
//! ever committed.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use super::opencode::MODEL;
use super::transcript::now;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS schema_version (version INTEGER PRIMARY KEY);
CREATE TABLE IF NOT EXISTS sessions (id TEXT PRIMARY KEY, name TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '', session_type TEXT NOT NULL DEFAULT 'user',
    working_dir TEXT NOT NULL, created_at TIMESTAMP, updated_at TIMESTAMP,
    accumulated_total_tokens INTEGER, accumulated_input_tokens INTEGER,
    accumulated_output_tokens INTEGER, accumulated_cache_read_tokens INTEGER,
    accumulated_cache_write_tokens INTEGER, model_config_json TEXT, parent_session_id TEXT);
CREATE TABLE IF NOT EXISTS messages (id INTEGER PRIMARY KEY AUTOINCREMENT, message_id TEXT,
    session_id TEXT NOT NULL, role TEXT NOT NULL, content_json TEXT NOT NULL,
    created_timestamp INTEGER NOT NULL, metadata_json TEXT);
CREATE TABLE IF NOT EXISTS usage_ledger (id INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL, created_timestamp INTEGER NOT NULL, model TEXT, input_tokens INTEGER,
    output_tokens INTEGER, total_tokens INTEGER, cache_read_tokens INTEGER,
    cache_write_tokens INTEGER, cost REAL, cost_source TEXT, is_compaction INTEGER DEFAULT 0);";

/// `(fresh input, output, cache read, cache write)`.
type Tokens = (u64, u64, u64, u64);

pub struct Recipe {
    pub id: String,
    pub parent: Option<String>,
    pub kind: &'static str,
    folder: PathBuf,
    start: i64,
    clock: i64,
    tools: usize,
    messages: Vec<Value>,
    ledger: Vec<(i64, Option<&'static str>, Tokens, bool)>,
}

impl Recipe {
    /// A session a day ago in `folder`, opened by a prompt.
    pub fn new(id: &str, folder: &Path) -> Self {
        let start = (now() - Duration::days(1)).timestamp();
        let mut recipe = Recipe {
            id: id.to_owned(),
            parent: None,
            kind: "user",
            folder: folder.to_owned(),
            start,
            clock: start,
            tools: 0,
            messages: vec![],
            ledger: vec![],
        };
        recipe.say("user", json!([{"type": "text", "text": "please"}]));
        recipe
    }

    fn say(&mut self, role: &str, content: Value) {
        self.messages.push(
            json!({"id": format!("m{}", self.messages.len()), "role": role,
                "created": self.clock, "content": content,
                "metadata": {"userVisible": true, "agentVisible": true}}),
        );
    }

    pub fn prompt(&mut self, text: &str) -> &mut Self {
        self.clock += 5;
        self.say("user", json!([{"type": "text", "text": text}]));
        self
    }

    /// One response.
    pub fn call(&mut self, tokens: Tokens) -> &mut Self {
        self.clock += 5;
        self.say("assistant", json!([{"type": "text", "text": "ok"}]));
        self.ledger.push((self.clock, Some(MODEL), tokens, false));
        self
    }

    pub fn calls(&mut self, n: usize) -> &mut Self {
        for _ in 0..n {
            self.call((0, 100, 10_000, 1000));
        }
        self
    }

    /// The summary that replaces the context.
    pub fn compaction(&mut self) -> &mut Self {
        self.clock += 5;
        self.ledger
            .push((self.clock, Some(MODEL), (0, 500, 100_000, 0), true));
        self
    }

    /// What goose moved to the ledger from before it had one.
    pub fn carried(&mut self, tokens: Tokens) -> &mut Self {
        self.ledger.push((self.clock, None, tokens, false));
        self
    }

    /// A tool with its result, as goose stores it: `{status, value}` or `{status, error}`.
    pub fn tool(&mut self, name: &str, arguments: Value, result: Value) -> &mut Self {
        self.tools += 1;
        let id = format!("call_{}", self.tools);
        let call = json!({"status": "success", "value": {"name": name, "arguments": arguments}});
        // The message is stored before the tokens of its call.
        self.say(
            "assistant",
            json!([{"type": "toolRequest", "id": id, "toolCall": call}]),
        );
        self.clock += 2;
        self.ledger
            .push((self.clock, Some(MODEL), (0, 100, 10_000, 1000), false));
        self.say(
            "user",
            json!([{"type": "toolResponse", "id": id, "toolResult": result}]),
        );
        self
    }

    pub fn shell(&mut self, line: &str, exit: i32, output: &str) -> &mut Self {
        let result = json!({"status": "success", "value": {
            "content": [{"type": "text", "text": output}],
            "structuredContent": {"stdout": output, "stderr": "", "exit_code": exit},
            "isError": exit != 0}});
        self.tool("developer__shell", json!({"command": line}), result)
    }

    fn sum(&self) -> Tokens {
        self.ledger.iter().fold((0, 0, 0, 0), |a, (_, _, b, _)| {
            (a.0 + b.0, a.1 + b.1, a.2 + b.2, a.3 + b.3)
        })
    }

    pub fn save(&self, db: &Connection) {
        self.save_without_ledger(db);
        for (ts, model, (fresh, output, read, write), compaction) in &self.ledger {
            let input = fresh + read + write;
            let source = model.map_or("carried_forward", |_| "provider");
            db.execute(
                "INSERT INTO usage_ledger (session_id, created_timestamp, model, input_tokens,
                    output_tokens, total_tokens, cache_read_tokens, cache_write_tokens, cost_source,
                    is_compaction) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    self.id,
                    ts,
                    model,
                    input,
                    output,
                    input + output,
                    read,
                    write,
                    source,
                    compaction
                ],
            )
            .unwrap();
        }
    }

    /// As before goose recorded the tokens of each call: only their sum.
    pub fn save_without_ledger(&self, db: &Connection) {
        db.execute_batch(SCHEMA).unwrap();
        let time = |secs: i64| {
            let time = DateTime::from_timestamp(secs, 0).unwrap();
            time.format("%Y-%m-%d %H:%M:%S").to_string()
        };
        let (fresh, output, read, write) = self.sum();
        let input = fresh + read + write;
        db.execute(
            "INSERT INTO sessions VALUES (?1, ?2, '', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                self.id,
                format!("Talk {}", self.id),
                self.kind,
                self.folder.to_string_lossy(),
                time(self.start),
                time(self.clock),
                input + output,
                input,
                output,
                read,
                write,
                json!({"model_name": MODEL}).to_string(),
                self.parent
            ],
        )
        .unwrap();
        for m in &self.messages {
            db.execute(
                "INSERT INTO messages (message_id, session_id, role, content_json,
                    created_timestamp, metadata_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    m["id"].as_str(),
                    self.id,
                    m["role"].as_str(),
                    m["content"].to_string(),
                    m["created"].as_i64(),
                    m["metadata"].to_string()
                ],
            )
            .unwrap();
        }
    }

    /// The file of the versions before the database.
    pub fn save_jsonl(&self, home: &Path) {
        let (fresh, output, read, write) = self.sum();
        let input = fresh + read + write;
        let mut text =
            json!({"working_dir": self.folder, "description": format!("Talk {}", self.id),
            "message_count": self.messages.len(), "accumulated_total_tokens": input + output,
            "accumulated_input_tokens": input, "accumulated_output_tokens": output})
            .to_string();
        for m in &self.messages {
            text += &format!("\n{m}");
        }
        super::write(
            &root(home).join(format!("{}.jsonl", self.id)),
            &(text + "\n"),
        );
    }
}

pub fn root(home: &Path) -> PathBuf {
    home.join(".local/share/goose/sessions")
}

pub fn database(home: &Path) -> Connection {
    super::opencode::open(&root(home).join("sessions.db"))
}
