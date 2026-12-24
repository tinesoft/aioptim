//! Writes sessions the way VS Code does for Copilot: see
//! `.scratch/aioptim/research/harness-store-copilot-vscode.md`. No real session is ever committed.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};

use super::transcript::{now, write};

pub const MODEL: &str = "claude-opus-5-6";

pub fn user(home: &Path) -> PathBuf {
    home.join(".config/Code/User")
}

pub struct Chat {
    pub id: String,
    /// The object VS Code logs the changes of.
    pub session: Value,
    folder: PathBuf,
    clock: DateTime<Utc>,
    ids: u32,
}

impl Chat {
    /// A session a day ago in the project `folder`, opened by a prompt.
    pub fn new(id: &str, folder: &Path) -> Self {
        let clock = now() - Duration::days(1);
        let mut c = Chat {
            id: id.to_owned(),
            session: json!({"version": 3, "sessionId": id, "customTitle": format!("Chat {id}"),
                "creationDate": clock.timestamp_millis(), "requests": []}),
            folder: folder.to_owned(),
            clock,
            ids: 0,
        };
        c.prompt("please");
        c
    }

    fn time(&mut self, seconds: i64) -> i64 {
        self.clock += Duration::seconds(seconds);
        self.clock.timestamp_millis()
    }

    pub fn prompt(&mut self, text: &str) -> &mut Self {
        self.ids += 1;
        let request = json!({"requestId": format!("r{}", self.ids), "timestamp": self.time(5),
            "message": {"text": text, "parts": []}, "modelId": "copilot/claude-opus-5.6",
            "elapsedMs": 1000, "response": [],
            "result": {"metadata": {"toolCallRounds": [], "toolCallResults": {}}}});
        self.session["requests"]
            .as_array_mut()
            .unwrap()
            .push(request);
        self
    }

    /// The last request.
    pub fn request(&mut self) -> &mut Value {
        let requests = self.session["requests"].as_array_mut().unwrap();
        requests.last_mut().unwrap()
    }

    /// A call of the model that asks for these tools.
    pub fn round(&mut self, calls: Value) -> &mut Self {
        self.ids += 1;
        let round = json!({"id": format!("{}-{}", self.id, self.ids), "response": "ok",
            "timestamp": self.time(5), "toolInputRetry": 0, "toolCalls": calls});
        let rounds = &mut self.request()["result"]["metadata"]["toolCallRounds"];
        rounds.as_array_mut().unwrap().push(round);
        self
    }

    pub fn say(&mut self) -> &mut Self {
        self.round(json!([]))
    }

    /// A tool with the text the model got; `part` adds to what VS Code shows of it.
    pub fn tool(&mut self, name: &str, args: Value, text: &str, part: Value) -> &mut Self {
        let id = format!("call_{}_{}", self.id, self.ids + 1);
        let asked = format!("{id}__vscode-1");
        self.round(json!([{"id": asked, "name": name, "arguments": args.to_string()}]));
        let (started, completed) = (self.time(1), self.time(1));
        let mut shown = json!({"kind": "toolInvocationSerialized", "toolCallId": id,
            "toolId": name, "isComplete": true, "isConfirmed": {"type": 1},
            "startedAt": started, "completedAt": completed});
        for (key, value) in part.as_object().into_iter().flatten() {
            shown[key] = value.clone();
        }
        let request = self.request();
        request["result"]["metadata"]["toolCallResults"][asked.as_str()] =
            json!({"content": [{"$mid": 21, "value": text}]});
        request["response"].as_array_mut().unwrap().push(shown);
        self
    }

    pub fn read(&mut self, file: &Path, text: &str) -> &mut Self {
        let args = json!({"filePath": file, "startLine": 1, "endLine": 400});
        self.tool("read_file", args, text, json!({}))
    }

    /// A command that ran for some seconds, after the user took a minute to allow it.
    pub fn shell(&mut self, command: &str, exit: i32, seconds: i64, output: &str) -> &mut Self {
        let asked = self.clock + Duration::seconds(6);
        let ran = (asked + Duration::seconds(60)).timestamp_millis();
        let data = json!({"kind": "terminal", "commandLine": {"original": command},
            "terminalCommandOutput": {"text": output},
            "terminalCommandState": {"exitCode": exit, "timestamp": ran,
                "duration": seconds * 1000}});
        let part = json!({"toolSpecificData": data, "isConfirmed": {"type": 4},
            "completedAt": ran + seconds * 1000});
        let args = json!({"command": command, "mode": "sync"});
        self.tool("run_in_terminal", args, output, part);
        self.clock += Duration::seconds(60 + seconds);
        self
    }

    /// In the folder of its window. As a log it has the first request in its first line, and the
    /// others after one that is replaced.
    pub fn save(&self, home: &Path, log: bool) -> PathBuf {
        let window = user(home).join("workspaceStorage/w1");
        let folder = json!({"folder": format!("file://{}", self.folder.display())});
        write(&window.join("workspace.json"), &folder.to_string());
        self.save_in(&window.join("chatSessions"), log)
    }

    pub fn save_in(&self, folder: &Path, log: bool) -> PathBuf {
        let path = folder.join(format!(
            "{}.{}",
            self.id,
            if log { "jsonl" } else { "json" }
        ));
        if !log {
            write(&path, &self.session.to_string());
            return path;
        }
        let requests = self.session["requests"].as_array().unwrap();
        let mut first = self.session.clone();
        first["requests"] = json!([requests[0], {"requestId": "gone", "message": "gone"}]);
        first["requests"][0]["response"] = json!([]);
        first["customTitle"] = json!(null);
        let lines = [
            json!({"kind": 0, "v": first}),
            json!({"kind": 2, "k": ["requests"], "i": 1, "v": requests[1..]}),
            json!({"kind": 2, "k": ["requests", 0, "response"], "v": requests[0]["response"]}),
            json!({"kind": 1, "k": ["customTitle"], "v": self.session["customTitle"]}),
            json!({"kind": 1, "k": ["inputState"], "v": {"inputText": "draft"}}),
            json!({"kind": 3, "k": ["inputState", "inputText"]}),
        ];
        let lines = lines.map(|l| format!("{l}\n"));
        write(&path, &lines.concat());
        path
    }
}
