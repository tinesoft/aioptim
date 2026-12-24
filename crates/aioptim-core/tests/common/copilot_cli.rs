//! Writes sessions the way Copilot CLI does: see
//! `.scratch/aioptim/research/harness-store-copilot-cli.md`. No real session is ever committed.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::{json, Value};

use super::transcript::{now, write};

pub const MODEL: &str = "claude-opus-5-6";

pub struct Chat {
    pub id: String,
    pub events: Vec<Value>,
    pub clock: DateTime<Utc>,
    /// Set for what a subagent does.
    pub agent: Option<String>,
}

impl Chat {
    /// A session a day ago in the project `folder`, opened by a prompt.
    pub fn new(id: &str, folder: &Path) -> Self {
        let clock = now() - Duration::days(1);
        let mut c = Chat {
            id: id.to_owned(),
            events: vec![],
            clock,
            agent: None,
        };
        let start = json!({"sessionId": id, "version": 1, "producer": "copilot-agent",
            "copilotVersion": "1.0.124", "startTime": clock.to_rfc3339(),
            "selectedModel": "claude-opus-5.6", "context": {"cwd": folder}});
        c.event("session.start", start);
        c.prompt("please");
        c
    }

    pub fn wait(&mut self, seconds: i64) -> &mut Self {
        self.clock += Duration::seconds(seconds);
        self
    }

    pub fn event(&mut self, kind: &str, data: Value) -> &mut Self {
        self.wait(1);
        let mut event = json!({"id": format!("{}-{}", self.id, self.events.len()),
            "timestamp": self.clock.to_rfc3339_opts(SecondsFormat::Millis, true),
            "parentId": null, "type": kind, "data": data});
        if let Some(agent) = &self.agent {
            event["agentId"] = json!(agent);
        }
        self.events.push(event);
        self
    }

    pub fn prompt(&mut self, text: &str) -> &mut Self {
        self.event("user.message", json!({"content": text}))
    }

    /// A response of the model that asks for these tools, and its id.
    pub fn respond(&mut self, tools: Value) -> String {
        let id = format!("api-{}-{}", self.id, self.events.len());
        let message = json!({"messageId": format!("m-{id}"), "apiCallId": id, "content": "ok",
            "model": "claude-opus-5.6", "toolRequests": tools});
        self.event("assistant.message", message);
        id
    }

    pub fn say(&mut self) -> &mut Self {
        self.respond(json!([]));
        self
    }

    /// The model asks for a tool, which starts. Gives its id.
    pub fn ask(&mut self, name: &str, args: Value) -> String {
        let id = format!("call-{}-{}", self.id, self.events.len());
        self.respond(json!([{"toolCallId": id, "name": name, "arguments": args}]));
        let start = json!({"toolCallId": id, "toolName": name, "arguments": args});
        self.event("tool.execution_start", start);
        id
    }

    /// `more` adds to the event or replaces parts of it.
    pub fn answer(&mut self, id: &str, text: &str, more: Value) -> &mut Self {
        let mut data = json!({"toolCallId": id, "success": true, "result": {"content": text}});
        for (key, value) in more.as_object().into_iter().flatten() {
            data[key] = value.clone();
        }
        self.event("tool.execution_complete", data)
    }

    pub fn read(&mut self, file: &Path, text: &str) -> &mut Self {
        let id = self.ask("view", json!({"path": file}));
        self.answer(&id, text, json!({}))
    }

    /// A command that ran for some seconds, after the user took a minute to allow it.
    pub fn shell(&mut self, command: &str, exit: i32, seconds: i64, output: &str) -> &mut Self {
        let id = self.ask("bash", json!({"command": command}));
        self.permission(&id, "approved", 60).wait(seconds - 1);
        let text = format!("{output}\n<exited with exit code {exit}>");
        self.answer(&id, &text, json!({"shellExecution": {"exitCode": exit}}))
    }

    pub fn permission(&mut self, tool: &str, answer: &str, seconds: i64) -> &mut Self {
        let request = json!({"requestId": format!("p-{tool}"),
            "permissionRequest": {"kind": "shell", "toolCallId": tool}});
        self.event("permission.requested", request)
            .wait(seconds - 1);
        let answer = json!({"requestId": format!("p-{tool}"), "result": {"kind": answer},
            "decisionSource": "human_response"});
        self.event("permission.completed", answer)
    }

    pub fn folder(&self, home: &Path) -> PathBuf {
        home.join(".copilot/session-state").join(&self.id)
    }

    pub fn save(&self, home: &Path) -> PathBuf {
        let folder = self.folder(home);
        let about = format!("id: {0}\nname: \"Chat {0}\"\nuser_named: false\n", self.id);
        write(&folder.join("workspace.yaml"), &about);
        let path = folder.join("events.jsonl");
        write(&path, &lines(&self.events));
        path
    }
}

pub fn lines(events: &[Value]) -> String {
    events.iter().map(|e| format!("{e}\n")).collect()
}
