//! Writes Devin's session database: see `.scratch/aioptim/research/harness-store-devin.md`. No real
//! session is ever committed.

use std::path::Path;

use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use super::transcript::now;

pub const MODEL: &str = "gpt-5.5";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sessions (id TEXT PRIMARY KEY, working_directory TEXT NOT NULL,
    backend_type TEXT NOT NULL, model TEXT NOT NULL, agent_mode TEXT NOT NULL,
    created_at INTEGER NOT NULL, last_activity_at INTEGER NOT NULL, title TEXT,
    main_chain_id INTEGER, hidden INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS message_nodes (row_id INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL, node_id INTEGER NOT NULL, parent_node_id INTEGER,
    chat_message TEXT NOT NULL, created_at INTEGER NOT NULL, metadata TEXT,
    UNIQUE(session_id, node_id));";

pub struct Chat {
    pub id: String,
    pub hidden: bool,
    folder: String,
    clock: DateTime<Utc>,
    /// Each message with its parent: a node's id is its place, from 1.
    nodes: Vec<(Option<usize>, String)>,
    /// The end of the main chain.
    tip: Option<usize>,
}

impl Chat {
    /// A session a day ago in `folder`, opened by a prompt.
    pub fn new(id: &str, folder: &Path) -> Self {
        let mut chat = Chat {
            id: id.to_owned(),
            hidden: false,
            folder: folder.display().to_string(),
            clock: now() - Duration::days(1),
            nodes: vec![],
            tip: None,
        };
        chat.add(json!({"role": "system", "content": "You are Devin.", "metadata": {}}));
        chat.prompt(&format!("please do {id}"));
        chat
    }

    /// Adds a message to the main chain.
    pub fn add(&mut self, message: Value) -> &mut Self {
        self.nodes.push((self.tip, message.to_string()));
        self.tip = Some(self.nodes.len());
        self
    }

    /// Adds a message that leaves the main chain at its end.
    pub fn aside(&mut self, message: Value) -> &mut Self {
        self.nodes.push((self.tip, message.to_string()));
        self
    }

    pub fn prompt(&mut self, text: &str) -> &mut Self {
        self.add(json!({"role": "user", "content": text, "metadata": {"is_user_input": true}}))
    }

    /// A response: 1,000 fresh, 10,000 cached and 500 written to the cache, 100 out.
    pub fn response(&mut self, model: &str, tools: Value) -> Value {
        self.clock += Duration::seconds(5);
        json!({"role": "assistant", "content": "", "tool_calls": tools, "metadata": {
            "request_id": format!("{}-{}", self.id, self.nodes.len()), "generation_model": model,
            "created_at": self.clock, "is_user_input": null, "metrics": {"input_tokens": 1000,
                "output_tokens": 100, "cache_read_tokens": 10_000, "cache_creation_tokens": 500}}})
    }

    pub fn say(&mut self) -> &mut Self {
        let response = self.response(MODEL, json!([]));
        self.add(response)
    }

    pub fn tool(&mut self, name: &str, arguments: Value, text: &str) -> &mut Self {
        let id = format!("call_{}", self.nodes.len());
        let tools = json!([{"id": id, "index": 0, "kind": "function", "name": name,
            "arguments": arguments}]);
        let response = self.response(MODEL, tools);
        self.add(response)
            .add(json!({"role": "tool", "content": text, "tool_call_id": id, "metadata": {}}))
    }

    /// Replaces the last message with something that can't be read.
    pub fn garble(&mut self) -> &mut Self {
        self.nodes.last_mut().unwrap().1 = "{not json".to_owned();
        self
    }

    pub fn save(&self, db: &Connection) {
        let times = [now() - Duration::days(1), self.clock].map(|t| t.timestamp());
        db.execute(
            "INSERT INTO sessions VALUES (?1, ?2, 'Windsurf', ?3, 'bypass', ?4, ?5, ?6, ?7, ?8)",
            params![
                self.id,
                self.folder,
                MODEL,
                times[0],
                times[1],
                format!("Talk {}", self.id),
                self.tip,
                self.hidden
            ],
        )
        .unwrap();
        for (n, (parent, message)) in self.nodes.iter().enumerate() {
            db.execute(
                "INSERT INTO message_nodes (session_id, node_id, parent_node_id, chat_message,
                    created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![self.id, n + 1, parent, message, times[1]],
            )
            .unwrap();
        }
    }
}

pub fn open(path: &Path) -> Connection {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let db = Connection::open(path).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db
}

pub fn database(home: &Path) -> Connection {
    open(&home.join(".local/share/devin/cli/sessions.db"))
}
