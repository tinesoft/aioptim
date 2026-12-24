//! Writes the task folders Cline kept before its CLI, and Kilo Code's archived extension, which was
//! made from it: see `.scratch/aioptim/research/harness-store-cline.md` and
//! `harness-store-kilo-code.md`. No real session is ever committed.

use std::path::{Path, PathBuf};

use chrono::Duration;
use serde_json::{json, Value};

use super::opencode::MODEL;
use super::transcript::{now, write};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Cline,
    Kilo,
}

pub struct Task {
    kind: Kind,
    /// Tools written as XML in the text, as before the providers' own tool calls were used.
    xml: bool,
    id: String,
    cwd: PathBuf,
    clock: i64,
    tools: usize,
    history: Vec<Value>,
    ui: Vec<Value>,
}

impl Task {
    /// A task a day ago in `cwd`, opened by a prompt.
    pub fn new(kind: Kind, xml: bool, id: &str, cwd: &Path) -> Self {
        let apart: i64 = id.bytes().map(i64::from).sum::<i64>() * 1007;
        let mut task = Task {
            kind,
            xml,
            id: id.to_owned(),
            cwd: cwd.to_owned(),
            clock: (now() - Duration::days(1)).timestamp_millis() + apart,
            tools: 0,
            history: vec![],
            ui: vec![],
        };
        let place = match kind {
            Kind::Cline => "Working",
            Kind::Kilo => "Workspace",
        };
        let model = match kind {
            Kind::Cline => String::new(),
            Kind::Kilo => format!("<model>{MODEL}</model>\n"),
        };
        let details = format!(
            "<environment_details>\n{model}# Current {place} Directory ({}) Files\nsrc/\n</environment_details>",
            cwd.display()
        );
        task.say("text", "please");
        task.user(vec![
            json!({"type": "text", "text": "<task>\nplease\n</task>"}),
            json!({"type": "text", "text": details}),
        ]);
        task
    }

    pub fn say(&mut self, say: &str, text: &str) -> &mut Self {
        self.ui
            .push(json!({"ts": self.clock, "type": "say", "say": say, "text": text}));
        self
    }

    fn user(&mut self, content: Vec<Value>) {
        self.history
            .push(json!({"role": "user", "content": content, "ts": self.clock}));
    }

    pub fn wait(&mut self, seconds: i64) -> &mut Self {
        self.clock += seconds * 1000;
        self
    }

    /// The user's answer to a finished task.
    pub fn feedback(&mut self, text: &str) -> &mut Self {
        self.wait(1).user(vec![
            json!({"type": "text", "text": format!("<feedback>\n{text}\n</feedback>")}),
        ]);
        self
    }

    /// One response: `(fresh input, output, cache read, cache write)`.
    pub fn call(&mut self, tokens: (u64, u64, u64, u64)) -> &mut Self {
        self.respond(tokens, json!([{"type": "text", "text": "ok"}]))
    }

    pub fn calls(&mut self, n: usize) -> &mut Self {
        for _ in 0..n {
            self.call((0, 100, 10_000, 1000));
        }
        self
    }

    fn respond(
        &mut self,
        (fresh, output, read, write): (u64, u64, u64, u64),
        content: Value,
    ) -> &mut Self {
        let input = match self.kind {
            Kind::Cline => fresh,
            Kind::Kilo => fresh + read + write,
        };
        let usage = json!({"request": "…", "tokensIn": input, "tokensOut": output,
            "cacheReads": read, "cacheWrites": write, "cost": 0.1});
        self.wait(5).say("api_req_started", &usage.to_string());
        self.wait(2);
        let mut message = json!({"role": "assistant", "content": content, "ts": self.clock});
        if self.kind == Kind::Cline {
            message["modelInfo"] =
                json!({"modelId": MODEL, "providerId": "anthropic", "mode": "act"});
        }
        self.history.push(message);
        self
    }

    /// A tool with its result. `params` are strings, as in the XML form.
    pub fn tool(&mut self, name: &str, params: Value, result: &str) -> &mut Self {
        self.tools += 1;
        let id = format!("toolu_{}", self.tools);
        let usage = (0, 100, 10_000, 1000);
        if self.xml {
            let params: String = params
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| format!("<{k}>{}</{k}>\n", v.as_str().unwrap()))
                .collect();
            let text = format!("Let me see.\n\n<{name}>\n{params}</{name}>");
            self.respond(usage, json!([{"type": "text", "text": text}]));
        } else {
            self.respond(
                usage,
                json!([{"type": "tool_use", "id": id, "name": name, "input": params}]),
            );
        }
        self.wait(1);
        let header = format!("[{name} for 'x'] Result:");
        let text = |t: String| json!({"type": "text", "text": t});
        let content = match (self.xml, self.kind) {
            (true, Kind::Kilo) => vec![text(header), text(result.to_owned())],
            (true, Kind::Cline) => vec![text(format!("{header}\n{result}"))],
            (false, Kind::Kilo) => {
                vec![json!({"type": "tool_result", "tool_use_id": id, "content": result})]
            }
            (false, Kind::Cline) => vec![json!({"type": "tool_result", "tool_use_id": id,
                "content": format!("{header}\n{result}")})],
        };
        self.user(content);
        self
    }

    /// `root` is the folder of the extension.
    pub fn save(&self, root: &Path) {
        let dir = root.join("tasks").join(&self.id);
        let text = |v: &Vec<Value>| serde_json::to_string(v).unwrap();
        write(
            &dir.join("api_conversation_history.json"),
            &text(&self.history),
        );
        write(&dir.join("ui_messages.json"), &text(&self.ui));
    }
}

/// Where the editor keeps the data of an extension.
pub fn extension(home: &Path, id: &str) -> PathBuf {
    home.join(".config/Code/User/globalStorage").join(id)
}
