//! Writes Codex CLI rollouts the way Codex does: see
//! `.scratch/aioptim/research/harness-store-codex.md`. No real session is ever committed.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::{json, Value};

use super::transcript::{now, write};

pub const MODEL: &str = "gpt-6.1-sol";

pub struct Rollout {
    pub id: String,
    cwd: PathBuf,
    start: DateTime<Utc>,
    pub clock: DateTime<Utc>,
    calls: u32,
    /// Input, cached input, output, reasoning.
    totals: [u64; 4],
    lines: Vec<Value>,
}

impl Rollout {
    /// A thread a day ago in the project folder `cwd`, opened by a prompt.
    pub fn new(n: u32, cwd: &Path) -> Self {
        Rollout::with_meta(n, cwd, json!({}))
    }

    pub fn with_meta(n: u32, cwd: &Path, meta: Value) -> Self {
        let start = now() - Duration::days(1) + Duration::minutes(n.into());
        let mut r = Rollout {
            id: format!("0193a1b2-c3d4-7e5f-8a9b-{n:012}"),
            cwd: cwd.to_owned(),
            start,
            clock: start,
            calls: 0,
            totals: [0; 4],
            lines: vec![],
        };
        let mut payload = json!({"id": r.id, "session_id": r.id, "cwd": cwd, "source": "cli",
            "timestamp": stamp(start), "originator": "codex_cli_rs", "cli_version": "0.176.0"});
        for (k, v) in meta.as_object().unwrap() {
            payload[k] = v.clone();
        }
        r.line("session_meta", payload);
        r.turn(MODEL);
        r.user("<environment_context>\n  <cwd>x</cwd>\n</environment_context>");
        r.user(&format!("please do {n}"));
        r
    }

    pub fn line(&mut self, kind: &str, payload: Value) -> &mut Self {
        let ordinal = self.lines.len();
        self.lines
            .push(json!({"timestamp": stamp(self.clock), "ordinal": ordinal,
            "type": kind, "payload": payload}));
        self
    }

    pub fn item(&mut self, payload: Value) -> &mut Self {
        self.line("response_item", payload)
    }

    pub fn event(&mut self, payload: Value) -> &mut Self {
        self.line("event_msg", payload)
    }

    pub fn wait(&mut self, seconds: i64) -> &mut Self {
        self.clock += Duration::seconds(seconds);
        self
    }

    pub fn turn(&mut self, model: &str) -> &mut Self {
        let turn = format!("{}-{}", self.id, self.lines.len());
        self.line(
            "turn_context",
            json!({"turn_id": turn, "cwd": self.cwd, "model": model}),
        )
    }

    pub fn user(&mut self, text: &str) -> &mut Self {
        self.item(json!({"type": "message", "role": "user",
            "content": [{"type": "input_text", "text": text}]}))
    }

    pub fn say(&mut self) -> &mut Self {
        self.item(json!({"type": "message", "role": "assistant",
            "content": [{"type": "output_text", "text": "ok"}]}))
    }

    /// What Codex writes once the tools of a response have ended: `(input, cached, output)`,
    /// where the input has the cached tokens in it.
    pub fn tokens(&mut self, (input, cached, output): (u64, u64, u64)) -> &mut Self {
        for (sum, n) in self.totals.iter_mut().zip([input, cached, output, 10]) {
            *sum += n;
        }
        self.repeat_tokens((input, cached, output))
    }

    /// The same count again, as after a change of the rate limits.
    pub fn repeat_tokens(&mut self, (input, cached, output): (u64, u64, u64)) -> &mut Self {
        let count = |[input, cached, output, reasoning]: [u64; 4]| {
            json!({"input_tokens": input, "cached_input_tokens": cached, "output_tokens": output,
                "reasoning_output_tokens": reasoning, "total_tokens": input + output})
        };
        let (total, last) = (count(self.totals), count([input, cached, output, 10]));
        self.event(json!({"type": "token_count", "rate_limits": null, "info": {
            "total_token_usage": total, "last_token_usage": last, "model_context_window": 272000}}))
    }

    /// What newer versions write as soon as a response has ended.
    pub fn usage_record(
        &mut self,
        id: &str,
        model: &str,
        (input, cached, written, output): (u64, u64, u64, u64),
    ) -> &mut Self {
        self.line(
            "token_usage_record",
            json!({"thread_id": self.id, "response_id": id, "model": model, "usage": {
                "input_tokens": input, "cached_input_tokens": cached,
                "cache_write_input_tokens": written, "output_tokens": output,
                "reasoning_output_tokens": 0, "total_tokens": input + output}}),
        )
    }

    fn call_id(&mut self) -> String {
        self.calls += 1;
        format!("call_{}_{}", self.id, self.calls)
    }

    /// A tool call without its result, and its id.
    pub fn ask(&mut self, name: &str, args: Value) -> String {
        let id = self.call_id();
        self.item(json!({"type": "function_call", "name": name, "call_id": id,
            "arguments": args.to_string()}));
        id
    }

    pub fn answer(&mut self, id: &str, output: &str) -> &mut Self {
        self.item(json!({"type": "function_call_output", "call_id": id, "output": output}))
    }

    /// A command that ran for `seconds`, and the tokens of its call.
    pub fn exec(&mut self, cmd: &str, exit: i32, seconds: i64, output: &str) -> &mut Self {
        let id = self.ask("exec_command", json!({"cmd": cmd, "workdir": self.cwd}));
        self.wait(seconds);
        self.answer(
            &id,
            &format!(
                "Chunk ID: a1b2c3\nWall time: {seconds}.0000 seconds\n\
                 Process exited with code {exit}\nOriginal token count: 9\nOutput:\n{output}"
            ),
        );
        self.tokens((10_000, 9_000, 100))
    }

    pub fn patch(&mut self, file: &str) -> &mut Self {
        let id = self.call_id();
        let patch =
            format!("*** Begin Patch\n*** Update File: {file}\n@@\n-a\n+b\n*** End Patch\n");
        self.item(
            json!({"type": "custom_tool_call", "name": "apply_patch", "call_id": id,
            "input": patch}),
        );
        self.item(json!({"type": "custom_tool_call_output", "call_id": id,
            "output": format!("Exit code: 0\nWall time: 0 seconds\nOutput:\nSuccess. Updated the following files:\nM {file}\n")}));
        self.tokens((10_000, 9_000, 100))
    }

    pub fn calls(&mut self, n: usize) -> &mut Self {
        for _ in 0..n {
            self.wait(5).say().tokens((10_000, 9_000, 100));
        }
        self
    }

    pub fn text(&self) -> String {
        self.lines.iter().map(|l| format!("{l}\n")).collect()
    }

    pub fn name(&self) -> String {
        let start = self.start.format("%Y-%m-%dT%H-%M-%S");
        format!("rollout-{start}-{}.jsonl", self.id)
    }

    /// Where Codex keeps it under `home`.
    pub fn path(&self, home: &Path) -> PathBuf {
        let day = self.start.format("%Y/%m/%d").to_string();
        home.join(".codex/sessions").join(day).join(self.name())
    }

    pub fn save(&self, home: &Path) -> PathBuf {
        let path = self.path(home);
        write(&path, &self.text());
        path
    }

    /// Compressed, in the archive.
    pub fn save_archived(&self, home: &Path) -> PathBuf {
        let name = format!("{}.zst", self.name());
        let path = home.join(".codex/archived_sessions").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let bytes = zstd::encode_all(self.text().as_bytes(), 3).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}
