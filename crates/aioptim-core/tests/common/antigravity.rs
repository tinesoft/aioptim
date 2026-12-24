//! Writes the conversations of Antigravity: see
//! `.scratch/aioptim/research/harness-store-antigravity.md`. No real session is ever committed.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use super::transcript::now;

pub const MODEL: &str = "gemini-3.6-flash";

fn varint(mut n: u64) -> Vec<u8> {
    let mut out = vec![];
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
    out
}

/// A protobuf field that holds a number.
pub fn num(field: u64, n: u64) -> Vec<u8> {
    [varint(field << 3), varint(n)].concat()
}

/// A protobuf field that holds a text, or a message made of the fields in `data`.
pub fn part(field: u64, data: impl AsRef<[u8]>) -> Vec<u8> {
    let data = data.as_ref();
    [
        varint(field << 3 | 2),
        varint(data.len() as u64),
        data.to_vec(),
    ]
    .concat()
}

pub fn time(field: u64, ts: DateTime<Utc>) -> Vec<u8> {
    part(field, num(1, ts.timestamp() as u64))
}

/// Input that the cache didn't have, output, and what it had.
pub fn usage(input: u64, output: u64, cached: u64) -> Vec<u8> {
    [num(2, input), num(3, output), num(5, cached)].concat()
}

/// The result of a tool, with a message about it when it is a command.
pub fn result(text: &str, exit: Option<i32>) -> Vec<u8> {
    let mut result = part(1, text);
    if let Some(exit) = exit {
        let run = num(1, i64::from(exit) as u64);
        let name = "type.googleapis.com/antigravity.RunCommand";
        result.extend(part(6, [part(1, name), part(2, run)].concat()));
    }
    part(140, part(2, result))
}

pub struct Step {
    pub kind: u64,
    pub status: u64,
    pub metadata: Vec<u8>,
    pub payload: Vec<u8>,
}

/// A conversation, in a database of its own.
pub struct Conversation {
    pub id: String,
    pub steps: Vec<Step>,
    /// What the model answered, and what it used.
    pub answers: Vec<Vec<u8>>,
    pub about: Vec<u8>,
    pub clock: DateTime<Utc>,
}

impl Conversation {
    /// A conversation a day ago in `folder`, opened by a prompt.
    pub fn new(id: &str, folder: &Path) -> Self {
        let uri = format!("file://{}", folder.display());
        let mut c = Conversation {
            id: id.to_owned(),
            steps: vec![],
            answers: vec![],
            about: part(1, part(1, uri)),
            clock: now() - Duration::days(1),
        };
        c.prompt("please");
        c
    }

    pub fn step(&mut self, kind: u64, status: u64, more: Vec<u8>, payload: Vec<u8>) -> &mut Self {
        self.clock += Duration::seconds(5);
        self.steps.push(Step {
            kind,
            status,
            metadata: [time(1, self.clock), more].concat(),
            payload,
        });
        self
    }

    pub fn prompt(&mut self, text: &str) -> &mut Self {
        self.step(14, 3, vec![], part(19, part(2, text)))
    }

    /// An answer of the model, whose first step is the next one.
    pub fn call(&mut self, usage: Vec<u8>) -> &mut Self {
        self.call_by(part(19, format!("{MODEL}-medium")), usage)
    }

    pub fn call_by(&mut self, model: Vec<u8>, usage: Vec<u8>) -> &mut Self {
        let id = format!("{}-{}", self.id, self.answers.len());
        let chat = [part(4, [usage, part(11, id)].concat()), model].concat();
        let first = varint(self.steps.len() as u64);
        self.answers.push([part(1, chat), part(2, first)].concat());
        self
    }

    /// Text of the model.
    pub fn say(&mut self, input: u64, output: u64, cached: u64) -> &mut Self {
        self.call(usage(input, output, cached));
        self.step(15, 3, vec![], part(20, part(1, "ok")))
    }

    /// A tool that ran for some seconds, after a wait for the user of a minute.
    pub fn tool(
        &mut self,
        name: &str,
        args: Value,
        status: u64,
        result: Vec<u8>,
        seconds: i64,
    ) -> &mut Self {
        let id = format!("call-{}-{}", self.id, self.steps.len());
        let ask = [part(1, id), part(2, name), part(3, args.to_string())].concat();
        let start = self.clock + Duration::seconds(65);
        let end = start + Duration::seconds(seconds);
        let more = [part(4, ask), time(32, start), time(8, end)].concat();
        self.step(9, status, more, result);
        self.clock = end;
        self
    }

    pub fn read(&mut self, file: &Path, text: &str) -> &mut Self {
        self.call(usage(0, 0, 0));
        self.tool("read_file", json!({"Path": file}), 3, result(text, None), 1)
    }

    pub fn shell(&mut self, command: &str, exit: i32, seconds: i64, output: &str) -> &mut Self {
        self.call(usage(0, 0, 0));
        let args = json!({"CommandLine": command, "WaitMsBeforeAsync": 5000});
        self.tool("run_command", args, 3, result(output, Some(exit)), seconds)
    }

    /// In the folder of one of the apps.
    pub fn save(&self, home: &Path, app: &str) -> PathBuf {
        let path = conversations(home, app).join(format!("{}.db", self.id));
        let db = super::opencode::open(&path);
        create(&db);
        for (n, s) in self.steps.iter().enumerate() {
            db.execute(
                "INSERT INTO steps VALUES (?1, ?2, ?3, ?4, ?5)",
                params![n, s.kind, s.status, s.metadata, s.payload],
            )
            .unwrap();
        }
        for (n, data) in self.answers.iter().enumerate() {
            db.execute("INSERT INTO gen_metadata VALUES (?1, ?2)", params![n, data])
                .unwrap();
        }
        db.execute(
            "INSERT INTO trajectory_metadata_blob VALUES ('main', ?1)",
            [&self.about],
        )
        .unwrap();
        path
    }
}

fn create(db: &Connection) {
    db.execute_batch(
        "CREATE TABLE steps (idx INTEGER PRIMARY KEY, step_type INTEGER, status INTEGER,
             metadata BLOB, step_payload BLOB);
         CREATE TABLE gen_metadata (idx INTEGER PRIMARY KEY, data BLOB);
         CREATE TABLE trajectory_metadata_blob (id TEXT PRIMARY KEY, data BLOB);",
    )
    .unwrap();
}

pub fn conversations(home: &Path, app: &str) -> PathBuf {
    home.join(".gemini").join(app).join("conversations")
}
