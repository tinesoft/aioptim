//! Writes opencode stores the way opencode does: see
//! `.scratch/aioptim/research/harness-store-opencode.md`. No real session is ever committed.

use std::path::{Path, PathBuf};

use chrono::Duration;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use super::transcript::{now, write};

pub const MODEL: &str = "claude-opus-5-6";

const V1: &str = "
CREATE TABLE IF NOT EXISTS project (id TEXT PRIMARY KEY, worktree TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS session (id TEXT PRIMARY KEY, project_id TEXT NOT NULL, parent_id TEXT,
    slug TEXT, directory TEXT NOT NULL, title TEXT NOT NULL, version TEXT,
    time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS message (id TEXT PRIMARY KEY, session_id TEXT NOT NULL,
    time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL, data TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS part (id TEXT PRIMARY KEY, message_id TEXT NOT NULL,
    session_id TEXT NOT NULL, time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL,
    data TEXT NOT NULL);";
const V2: &str = "
CREATE TABLE IF NOT EXISTS project (id TEXT PRIMARY KEY, worktree TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS session_v2 (id TEXT PRIMARY KEY, project_id TEXT NOT NULL,
    parent_id TEXT, slug TEXT, directory TEXT NOT NULL, title TEXT, version TEXT,
    time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS session_message (id TEXT PRIMARY KEY, session_id TEXT NOT NULL,
    type TEXT NOT NULL, seq INTEGER NOT NULL, time_created INTEGER NOT NULL,
    time_updated INTEGER NOT NULL, data TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS session_part (message_id TEXT NOT NULL, session_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL, type TEXT NOT NULL, call_id TEXT, time_created INTEGER NOT NULL,
    time_updated INTEGER NOT NULL, data TEXT NOT NULL, PRIMARY KEY (message_id, ordinal));";

struct Message {
    role: &'static str,
    created: i64,
    /// As version 1 writes it.
    data: Value,
    parts: Vec<Value>,
}

/// A session, to be written in any generation of the store.
pub struct Chat {
    pub id: String,
    pub parent: Option<String>,
    pub title: String,
    folder: PathBuf,
    start: i64,
    clock: i64,
    messages: Vec<Message>,
}

impl Chat {
    /// A session a day ago in `folder`, opened by a prompt.
    pub fn new(id: &str, folder: &Path) -> Self {
        // Apart, as sessions are: a response is known by its time.
        let apart: i64 = id.bytes().map(i64::from).sum::<i64>() * 1007;
        let start = (now() - Duration::days(1)).timestamp_millis() + apart;
        let mut chat = Chat {
            id: id.to_owned(),
            parent: None,
            title: format!("Chat {id}"),
            folder: folder.to_owned(),
            start,
            clock: start,
            messages: vec![],
        };
        chat.prompt("please");
        chat
    }

    fn message(&mut self, role: &'static str, data: Value, parts: Vec<Value>) -> &mut Self {
        self.messages.push(Message {
            role,
            created: self.clock,
            data,
            parts,
        });
        self
    }

    pub fn wait(&mut self, seconds: i64) -> &mut Self {
        self.clock += seconds * 1000;
        self
    }

    pub fn prompt(&mut self, text: &str) -> &mut Self {
        let time = json!({"created": self.clock});
        self.message(
            "user",
            json!({"role": "user", "time": time}),
            vec![json!({"type": "text", "text": text})],
        )
    }

    /// One response: `(input, output, reasoning, cache read, cache write)`.
    pub fn call(&mut self, tokens: (u64, u64, u64, u64, u64)) -> &mut Self {
        self.wait(1).respond(tokens, vec![])
    }

    pub fn calls(&mut self, n: usize) -> &mut Self {
        for _ in 0..n {
            self.wait(5).call((0, 100, 0, 10_000, 1000));
        }
        self
    }

    fn respond(
        &mut self,
        (input, output, reasoning, read, write): (u64, u64, u64, u64, u64),
        parts: Vec<Value>,
    ) -> &mut Self {
        let data = json!({"role": "assistant", "modelID": MODEL, "providerID": "anthropic",
            "time": {"created": self.clock, "completed": self.clock}, "cost": 0,
            "tokens": {"input": input, "output": output, "reasoning": reasoning,
                "cache": {"read": read, "write": write}}});
        self.message("assistant", data, parts)
    }

    pub fn failed(&mut self, error: Value) -> &mut Self {
        self.wait(1).respond((0, 0, 0, 0, 0), vec![]);
        self.messages.last_mut().unwrap().data["error"] = error;
        self
    }

    /// Forgets the tokens of every response so far, as an import from another harness does.
    pub fn untracked(&mut self) -> &mut Self {
        for m in self.messages.iter_mut().filter(|m| m.role == "assistant") {
            m.data["tokens"] = json!({"input": 0, "output": 0, "reasoning": 0,
                "cache": {"read": 0, "write": 0}});
        }
        self
    }

    /// The model's summary, which replaces the context.
    pub fn compaction(&mut self) -> &mut Self {
        let time = json!({"created": self.clock});
        let ask = json!({"role": "user", "time": time});
        self.message(
            "user",
            ask,
            vec![json!({"type": "compaction", "auto": true})],
        );
        self.call((0, 500, 0, 100_000, 0));
        self.messages.last_mut().unwrap().data["summary"] = json!(true);
        self
    }

    /// A tool, `seconds` long. `state` holds its input, output and metadata, as version 1 has it.
    pub fn tool(&mut self, name: &str, seconds: i64, mut state: Value) -> &mut Self {
        self.wait(1);
        let start = self.clock;
        state["time"] = json!({"start": start, "end": start + seconds * 1000});
        if state.get("status").is_none() {
            state["status"] = json!("completed");
        }
        let part = json!({"type": "tool", "tool": name, "callID": "c", "state": state});
        self.respond((0, 100, 0, 10_000, 1000), vec![part]);
        self.wait(seconds)
    }

    pub fn read(&mut self, file: &str, input: Value, output: &str, metadata: Value) -> &mut Self {
        let mut input = input;
        input["filePath"] = json!(self.folder.join(file));
        self.tool(
            "read",
            1,
            json!({"input": input, "output": output, "metadata": metadata}),
        )
    }

    pub fn bash(&mut self, command: &str, exit: i32, seconds: i64, output: &str) -> &mut Self {
        self.tool(
            "bash",
            seconds,
            json!({"input": {"command": command}, "output": output,
                "metadata": {"exit": exit, "output": output}}),
        )
    }

    pub fn edit(&mut self, file: &str) -> &mut Self {
        let input = json!({"filePath": self.folder.join(file), "oldString": "a"});
        self.tool(
            "edit",
            1,
            json!({"input": input, "output": "ok", "metadata": {}}),
        )
    }

    /// The last tool's result is dropped from the context, as versions 1 record it.
    pub fn prune_last(&mut self) -> &mut Self {
        self.messages.last_mut().unwrap().parts[0]["state"]["time"]["compacted"] =
            json!(self.clock);
        self
    }

    /// A copy under another id, as a fork is: new message ids, the same times and tokens.
    pub fn fork(&self, id: &str) -> Chat {
        Chat {
            id: id.to_owned(),
            parent: None,
            title: format!("{} (fork #1)", self.title),
            folder: self.folder.clone(),
            start: self.clock + 1,
            clock: self.clock + 1000,
            messages: self
                .messages
                .iter()
                .map(|m| Message {
                    role: m.role,
                    created: m.created,
                    data: m.data.clone(),
                    parts: m.parts.clone(),
                })
                .collect(),
        }
    }

    /// The JSON files of the versions before 1.2.
    pub fn save_json(&self, home: &Path) {
        let storage = root(home).join("storage");
        let put = |path: String, v: Value| {
            write(&storage.join(format!("{path}.json")), &v.to_string());
        };
        put(
            format!("session/prj/{}", self.id),
            json!({"id": self.id, "projectID": "prj", "directory": self.folder,
                "title": self.title, "time": {"created": self.start, "updated": self.clock}}),
        );
        for (n, m) in self.messages.iter().enumerate() {
            let id = format!("msg_{}_{n:03}", self.id);
            let mut data = m.data.clone();
            data["id"] = json!(id);
            put(format!("message/{}/{id}", self.id), data);
            for (k, part) in m.parts.iter().enumerate() {
                put(format!("part/{id}/prt_{k:03}"), part.clone());
            }
        }
    }

    pub fn save_v1(&self, db: &Connection) {
        db.execute_batch(V1).unwrap();
        self.head(db, "session");
        db.execute("DELETE FROM message WHERE session_id = ?1", [&self.id])
            .unwrap();
        db.execute("DELETE FROM part WHERE session_id = ?1", [&self.id])
            .unwrap();
        for (n, m) in self.messages.iter().enumerate() {
            let id = format!("msg_{}_{n:03}", self.id);
            db.execute(
                "INSERT INTO message VALUES (?1, ?2, ?3, ?3, ?4)",
                params![id, self.id, m.created, m.data.to_string()],
            )
            .unwrap();
            for (k, part) in m.parts.iter().enumerate() {
                db.execute(
                    "INSERT INTO part VALUES (?1, ?2, ?3, ?4, ?4, ?5)",
                    params![
                        format!("prt_{id}_{k:03}"),
                        id,
                        self.id,
                        m.created,
                        part.to_string()
                    ],
                )
                .unwrap();
            }
        }
    }

    /// The tables since version 2. Tools are in their own table when `split`.
    pub fn save_v2(&self, db: &Connection, split: bool) {
        db.execute_batch(V2).unwrap();
        self.head(db, "session_v2");
        for table in ["session_message", "session_part"] {
            db.execute(
                &format!("DELETE FROM {table} WHERE session_id = ?1"),
                [&self.id],
            )
            .unwrap();
        }
        for (n, m) in self.messages.iter().enumerate() {
            let id = format!("msg_{}_{n:03}", self.id);
            let is = |kind: &str| m.parts.first().is_some_and(|p| p["type"] == kind);
            let tools: Vec<Value> = m.parts.iter().filter_map(tool_v2).collect();
            let (kind, data) = if is("compaction") {
                continue;
            } else if m.data["summary"] == true {
                (
                    "compaction",
                    json!({"status": "completed", "reason": "auto", "summary": "",
                        "tokens": m.data["tokens"], "model": {"id": MODEL}, "time": m.data["time"]}),
                )
            } else if m.role == "user" {
                (
                    "user",
                    json!({"text": m.parts[0]["text"], "time": m.data["time"]}),
                )
            } else {
                let content = if split { vec![] } else { tools.clone() };
                let mut data = json!({"agent": "build", "content": content,
                    "model": {"id": MODEL, "providerID": "anthropic"},
                    "tokens": m.data["tokens"], "time": m.data["time"]});
                if let Some(error) = m.data.get("error") {
                    data["error"] = error.clone();
                }
                ("assistant", data)
            };
            db.execute(
                "INSERT INTO session_message VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6)",
                params![id, self.id, kind, n as i64, m.created, data.to_string()],
            )
            .unwrap();
            for (k, tool) in tools.iter().enumerate().filter(|_| split) {
                db.execute(
                    "INSERT INTO session_part VALUES (?1, ?2, ?3, 'tool', 'c', ?4, ?4, ?5)",
                    params![id, self.id, k as i64, m.created, tool.to_string()],
                )
                .unwrap();
            }
        }
    }

    fn head(&self, db: &Connection, table: &str) {
        db.execute(
            &format!(
                "INSERT OR REPLACE INTO {table} (id, project_id, parent_id, directory, title,
                    time_created, time_updated) VALUES (?1, 'prj', ?2, ?3, ?4, ?5, ?6)"
            ),
            params![
                self.id,
                self.parent,
                self.folder.to_string_lossy(),
                self.title,
                self.start,
                self.clock
            ],
        )
        .unwrap();
    }
}

/// A tool part as version 2 writes it: other names, the output as content, the times outside.
fn tool_v2(part: &Value) -> Option<Value> {
    let old = part.get("state")?;
    let name = match part["tool"].as_str()? {
        "bash" => "shell",
        "task" => "subagent",
        name => name,
    };
    let mut state = old.clone();
    let state_map = state.as_object_mut().unwrap();
    let time = state_map.remove("time").unwrap();
    if let Some(output) = state_map.remove("output") {
        state["content"] = json!([{"type": "text", "text": output}]);
    }
    if let Some(file) = old["input"].get("filePath") {
        state["input"]["path"] = file.clone();
    }
    if let Some(error) = old.get("error") {
        state["error"] = json!({"type": "tool.execution", "message": error});
    }
    Some(
        json!({"type": "tool", "id": "c", "name": name, "state": state,
        "time": {"created": time["start"], "ran": time["start"], "completed": time["end"]}}),
    )
}

pub fn root(home: &Path) -> PathBuf {
    home.join(".local/share/opencode")
}

/// opencode's database.
pub fn database(home: &Path) -> Connection {
    open(&root(home).join("opencode.db"))
}

/// A database open the way opencode keeps it: what is written stays in the `-wal` file.
pub fn open(path: &Path) -> Connection {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let db = Connection::open(path).unwrap();
    db.pragma_update(None, "journal_mode", "WAL").unwrap();
    db.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    db
}
