//! Writes Claude Code transcripts the way Claude Code does, so each test shows only the session
//! that matters to it. No real session is ever committed.

use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, SecondsFormat, TimeZone, Utc};
use serde_json::{json, Value};

/// When every test runs.
pub fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap()
}

/// Measured on real sessions.
const CHARS_PER_TOKEN: f64 = 2.4;

/// A tool result that takes `tokens`.
pub fn output(tokens: usize) -> String {
    "x".repeat((tokens as f64 * CHARS_PER_TOKEN) as usize)
}

pub struct Transcript {
    id: String,
    cwd: PathBuf,
    clock: DateTime<Utc>,
    model: String,
    context: u64,
    /// Tokens of tool results the next call sends for the first time.
    pending: u64,
    calls: u32,
    tools: u32,
    lines: Vec<Value>,
}

impl Transcript {
    /// A session `days` ago in the project folder `cwd`, opened by a prompt.
    pub fn new(id: &str, cwd: &Path, days: i64) -> Self {
        let mut t = Transcript {
            id: id.to_owned(),
            cwd: cwd.to_owned(),
            clock: now() - Duration::days(days),
            model: "claude-opus-5-6".to_owned(),
            context: 0,
            pending: 0,
            calls: 0,
            tools: 0,
            lines: vec![],
        };
        t.lines
            .push(json!({"type": "mode", "mode": "default", "sessionId": id}));
        t.prompt(&format!("please do {id}"));
        t
    }

    pub fn record(&mut self, mut v: Value) -> &mut Self {
        let base = json!({
            "sessionId": self.id, "cwd": self.cwd, "version": "2.1.341", "gitBranch": "main",
            "isSidechain": false, "userType": "external",
            "timestamp": self.clock.to_rfc3339_opts(SecondsFormat::Millis, true),
            "uuid": format!("{}-{}", self.id, self.lines.len()),
        });
        for (k, val) in base.as_object().unwrap() {
            v.as_object_mut()
                .unwrap()
                .entry(k.clone())
                .or_insert(val.clone());
        }
        self.lines.push(v);
        self
    }

    pub fn wait(&mut self, seconds: i64) -> &mut Self {
        self.clock += Duration::seconds(seconds);
        self
    }

    pub fn model(&mut self, model: &str) -> &mut Self {
        self.model = model.to_owned();
        self
    }

    pub fn prompt(&mut self, text: &str) -> &mut Self {
        self.record(json!({"type": "user", "message": {"role": "user", "content": text}}))
    }

    /// One response, whose usage is `(input, output, cache read, cache write)`.
    pub fn call_with(&mut self, usage: (u64, u64, u64, u64), content: Value) -> &mut Self {
        self.calls += 1;
        let id = format!("msg_{}_{}", self.id, self.calls);
        self.response(&id, usage, content)
    }

    pub fn response(
        &mut self,
        id: &str,
        (input, output, read, write): (u64, u64, u64, u64),
        content: Value,
    ) -> &mut Self {
        self.context = input + read + write;
        let model = self.model.clone();
        self.record(json!({"type": "assistant", "requestId": format!("req_{id}"), "message": {
            "id": id, "type": "message", "role": "assistant", "model": model, "content": content,
            "usage": {"input_tokens": input, "output_tokens": output,
                "cache_read_input_tokens": read, "cache_creation_input_tokens": write,
                "cache_creation": {"ephemeral_5m_input_tokens": write, "ephemeral_1h_input_tokens": 0}},
        }}))
    }

    /// A response that reads the whole context from the cache and adds 1,000 tokens to it, and
    /// the tool results since the last one.
    pub fn call(&mut self) -> &mut Self {
        self.next_call(json!([{"type": "text", "text": "ok"}]))
    }

    fn next_call(&mut self, content: Value) -> &mut Self {
        let (read, new) = (self.context, 1000 + std::mem::take(&mut self.pending));
        self.call_with((0, 100, read, new), content)
    }

    pub fn calls(&mut self, n: usize) -> &mut Self {
        for _ in 0..n {
            self.wait(10).call();
        }
        self
    }

    /// A tool, `seconds` long, and its result.
    pub fn tool(
        &mut self,
        name: &str,
        input: Value,
        seconds: i64,
        output: &str,
        error: bool,
    ) -> &mut Self {
        self.tools += 1;
        let id = format!("toolu_{}_{}", self.id, self.tools);
        self.next_call(json!([{"type": "tool_use", "id": id, "name": name, "input": input}]));
        self.pending += (output.chars().count() as f64 / CHARS_PER_TOKEN).ceil() as u64;
        self.wait(seconds);
        self.record(json!({"type": "user", "toolUseResult": output, "message": {"role": "user",
            "content": [{"type": "tool_result", "tool_use_id": id, "content": output, "is_error": error}]}}))
    }

    /// The structured result Claude Code keeps beside the last tool's text.
    pub fn result(&mut self, result: Value) -> &mut Self {
        self.lines.last_mut().unwrap()["toolUseResult"] = result;
        self
    }

    /// A whole read of a file of `lines` lines, whose result is about `tokens` long.
    pub fn read_lines(&mut self, file: &str, lines: u64, tokens: usize) -> &mut Self {
        self.read(file, tokens)
            .result(json!({"type": "text", "file": {
            "startLine": 1, "numLines": lines, "totalLines": lines}}))
    }

    /// An edit that replaces `old` by `new`.
    pub fn replace(&mut self, file: &str, old: &str, new: &str) -> &mut Self {
        let path = self.cwd.join(file);
        let input = json!({"file_path": path, "old_string": old, "new_string": new});
        self.tool("Edit", input, 1, "The file has been updated.", false)
    }

    /// A search that finds nothing.
    pub fn grep_nothing(&mut self, pattern: &str) -> &mut Self {
        self.tool(
            "Grep",
            json!({"pattern": pattern}),
            1,
            "No matches found",
            false,
        )
    }

    /// What Claude Code tells the model it can use.
    pub fn attachment(&mut self, attachment: Value) -> &mut Self {
        self.record(json!({"type": "attachment", "attachment": attachment}))
    }

    /// A shell command that changed `file`, as `sed -i` does.
    pub fn bash_edit(&mut self, command: &str, file: &str) -> &mut Self {
        self.bash_change(command, "changedFiles", file)
    }

    /// `how` is `changedFiles`, `createdFiles` or `deletedFiles`.
    pub fn bash_change(&mut self, command: &str, how: &str, file: &str) -> &mut Self {
        let path = self.cwd.join(file);
        self.bash(command, 1, "ok");
        self.lines.last_mut().unwrap()["toolUseResult"] = json!({
            "stdout": "ok", "stderr": "", "interrupted": false,
            "bashEditDiff": {how: [path], "files": [], "moreFiles": 0},
        });
        self
    }

    /// The last tool waited `seconds` for permission before it ran. Claude Code writes the
    /// record before the tool's own.
    pub fn waited(&mut self, seconds: i64) -> &mut Self {
        let at = self.lines.len() - 2;
        let asked = DateTime::parse_from_rfc3339(self.lines[at]["timestamp"].as_str().unwrap());
        let started = asked.unwrap() + Duration::seconds(seconds);
        let id = self.lines[at]["message"]["content"][0]["id"].clone();
        let record = json!({"type": "call-started", "sessionId": self.id, "toolUseId": id,
            "timestamp": started.to_rfc3339_opts(SecondsFormat::Millis, true)});
        self.lines.insert(at, record);
        self
    }

    /// A read whose result is about `tokens` long.
    pub fn read(&mut self, file: &str, tokens: usize) -> &mut Self {
        let path = self.cwd.join(file);
        self.tool(
            "Read",
            json!({"file_path": path}),
            1,
            &output(tokens),
            false,
        )
    }

    pub fn edit(&mut self, file: &str) -> &mut Self {
        let path = self.cwd.join(file);
        self.tool(
            "Edit",
            json!({"file_path": path, "old_string": "a", "new_string": "b"}),
            1,
            "The file has been updated.",
            false,
        )
    }

    pub fn bash(&mut self, command: &str, seconds: i64, output: &str) -> &mut Self {
        self.tool("Bash", json!({"command": command}), seconds, output, false)
    }

    pub fn fail(&mut self, command: &str, seconds: i64, output: &str) -> &mut Self {
        let text = format!("Exit code 1\n{output}");
        self.tool("Bash", json!({"command": command}), seconds, &text, true)
    }

    pub fn text(&self) -> String {
        self.lines.iter().map(|l| format!("{l}\n")).collect()
    }

    fn folder(&self, home: &Path) -> PathBuf {
        let name: String = self
            .cwd
            .to_string_lossy()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        home.join(".claude/projects").join(name)
    }

    /// Writes the transcript where Claude Code keeps it under `home`.
    pub fn save(&self, home: &Path) -> PathBuf {
        let path = self.folder(home).join(format!("{}.jsonl", self.id));
        write(&path, &self.text());
        path
    }

    /// Writes it as a subagent of `parent`.
    pub fn save_as_subagent(&self, home: &Path, parent: &Transcript) -> PathBuf {
        let path = parent
            .folder(home)
            .join(&parent.id)
            .join("subagents")
            .join(format!("{}.jsonl", self.id));
        write(&path, &self.text());
        path
    }
}

pub fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}
