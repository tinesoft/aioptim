//! Runs a retro through a harness the user already has: once, without a conversation, in an empty
//! temporary folder and with its tools off. ADR 0008 says where each flag comes from.
//!
//! An answer from a run that used a tool all the same is thrown away.

use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use aioptim_core::{Env, HarnessId, RetroRequest, RETRO_FOLDER};
use serde_json::{json, Value};

/// The harnesses that can run a retro, in the order they are offered.
pub const RUNNERS: [HarnessId; 3] = [HarnessId::Cla, HarnessId::Cdx, HarnessId::Opc];

/// A model takes a minute or two to write the answer.
const TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// An answer is a few kilobytes.
const MAX_OUTPUT: u64 = 16 * 1024 * 1024;
const AGENT: &str = "aioptim-retro";

/// The runners whose program is on the `PATH`.
pub fn installed(env: &Env) -> Vec<HarnessId> {
    let there = |h: &HarnessId| find(env, program(*h)).is_some();
    RUNNERS.into_iter().filter(there).collect()
}

/// What a runner can't switch off, to show before asking.
pub fn limits(harness: HarnessId) -> Option<&'static str> {
    match harness {
        HarnessId::Cdx => Some(
            "Codex can't turn off every tool. It runs in its read-only sandbox, without commands, \
             MCP servers or web search, and an answer that used a tool is thrown away.",
        ),
        HarnessId::Opc => Some(
            "opencode may still start the plugins and MCP servers you configured, but the model can't \
             use them. An answer that used a tool is thrown away.",
        ),
        _ => None,
    }
}

/// Sends the request and returns what the model wrote. Blocks until then: set `cancel` from
/// another thread to stop it. `model` is the one the estimate was made for.
///
/// Only call this after the user said yes: it sends session text to the harness's provider.
pub fn run(
    env: &Env,
    harness: HarnessId,
    request: &RetroRequest,
    model: Option<&str>,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let name = harness.info().name;
    let program = find(env, program(harness)).ok_or(format!("{name} is not on the PATH"))?;
    let folder = tempfile::Builder::new()
        .prefix(RETRO_FOLDER)
        .rand_bytes(12)
        .tempdir()
        .map_err(|e| format!("no temporary folder: {e}"))?;
    let mut command = Command::new(&program);
    // opencode takes its folder from `PWD`, which would still name the user's project.
    command.current_dir(folder.path()).env("PWD", folder.path());
    let input = match harness {
        HarnessId::Cla => {
            claude(&mut command, request, model);
            request.data.clone()
        }
        HarnessId::Cdx => {
            codex(env, &mut command, model)?;
            // Codex has no flag for a system prompt.
            format!("{}\nThe data:\n\n{}", request.instructions, request.data)
        }
        HarnessId::Opc => {
            opencode(&program, folder.path(), &mut command, request, cancel)?;
            request.data.clone()
        }
        _ => return Err(format!("{name} can't run a retro")),
    };
    let done = finish(command, input, cancel).map_err(|e| format!("{name}: {e}"))?;
    let answer = match harness {
        HarnessId::Cla => claude_answer(&done.output),
        HarnessId::Cdx => codex_answer(&done.output),
        _ => opencode_answer(&done.output),
    };
    match answer {
        Err(why) => Err(format!("{name}: {why}")),
        Ok(_) if !done.ok => Err(format!("{name} failed: {}", last_line(&done.errors))),
        Ok(None) => Err(format!(
            "{name} gave no answer: {}",
            last_line(&done.errors)
        )),
        Ok(Some(answer)) => Ok(answer),
    }
}

fn program(harness: HarnessId) -> &'static str {
    match harness {
        HarnessId::Cdx => "codex",
        HarnessId::Opc => "opencode",
        _ => "claude",
    }
}

/// Finds a program on the `PATH` of `env`. npm installs these as `.cmd` files on Windows.
fn find(env: &Env, name: &str) -> Option<PathBuf> {
    let endings: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd"]
    } else {
        &[""]
    };
    let path = OsString::from(env.var("PATH")?);
    std::env::split_paths(&path)
        .filter(|folder| folder.is_absolute())
        .flat_map(|folder| {
            endings
                .iter()
                .map(move |e| folder.join(format!("{name}{e}")))
        })
        .find(|p| p.is_file())
}

/// `--tools ""` removes the built-in tools and `--safe-mode` the user's hooks, plugins, MCP servers
/// and agent files. The other two are for MCP servers that come from elsewhere.
fn claude(command: &mut Command, request: &RetroRequest, model: Option<&str>) {
    command
        .args(["--print", "--tools", "", "--safe-mode"])
        .args(["--strict-mcp-config", "--disallowedTools", "mcp__*"])
        .args(["--disable-slash-commands", "--no-session-persistence"])
        .args(["--permission-mode", "dontAsk", "--output-format", "json"])
        .args(["--system-prompt", request.instructions])
        .env("CLAUDE_CODE_DISABLE_ARTIFACT", "1");
    if let Some(model) = model {
        command.args(["--model", model]);
    }
}

fn codex(env: &Env, command: &mut Command, model: Option<&str>) -> Result<(), String> {
    let home = env.var("CODEX_HOME").map(PathBuf::from);
    let config = home
        .unwrap_or_else(|| env.home().join(".codex"))
        .join("config.toml");
    // Without the user's config there are no MCP servers and no hooks, but also no provider: the
    // excerpts would go to one the user didn't choose.
    if fs::read_to_string(config).is_ok_and(|text| text.lines().any(names_provider)) {
        return Err(
            "Codex is set to a provider of your own in config.toml, which a retro can't use \
             without your MCP servers and hooks. Run it with another harness."
                .to_owned(),
        );
    }
    command
        .args(["exec", "--ephemeral", "--ignore-user-config"])
        .args(["--ignore-rules", "--skip-git-repo-check"])
        .args(["--sandbox", "read-only", "--json"])
        .args(["--config", "web_search=\"disabled\""]);
    for feature in [
        "shell_tool",
        "view_image",
        "multi_agent",
        "apps",
        "remote_plugin",
        "hooks",
        "goals",
        "memories",
    ] {
        command.args(["--disable", feature]);
    }
    if let Some(model) = model {
        command.args(["--model", model]);
    }
    command.arg("-");
    Ok(())
}

/// Whether a line of Codex's config chooses where requests go.
fn names_provider(line: &str) -> bool {
    let key = line.split_once('=').map_or("", |(key, _)| key.trim());
    matches!(
        key,
        "model_provider" | "openai_base_url" | "chatgpt_base_url" | "profile"
    )
}

/// Defines an agent that may do nothing, and denies everything to any other. Version 1 and 2 spell
/// that differently.
fn opencode(
    program: &Path,
    folder: &Path,
    command: &mut Command,
    request: &RetroRequest,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let mut ask = Command::new(program);
    ask.arg("--version").current_dir(folder);
    let version = finish(ask, String::new(), cancel).map_err(|e| format!("opencode: {e}"))?;
    // Version 1 prints `1.19.6`, version 2 `opencode v2.6.7`.
    let version = version.output.split_whitespace().last();
    let version = version
        .unwrap_or_default()
        .trim_start_matches('v')
        .to_owned();
    let config = match version.split('.').next() {
        Some("1") => json!({
            "permission": {"*": "deny"},
            "share": "disabled",
            "agent": {AGENT: {
                "mode": "primary", "prompt": request.instructions, "permission": {"*": "deny"},
            }},
        }),
        Some("2") => {
            let nothing = json!([{"action": "*", "resource": "*", "effect": "deny"}]);
            json!({
                "permissions": nothing,
                "share": "disabled",
                "agents": {AGENT: {
                    "mode": "primary", "system": request.instructions, "permissions": nothing,
                }},
            })
        }
        _ => {
            return Err(format!(
                "opencode {version}: only versions 1 and 2 are known to turn their tools off"
            ))
        }
    };
    let config = config.to_string();
    fs::write(folder.join("opencode.json"), &config).map_err(|e| e.to_string())?;
    if version.starts_with('1') {
        // Over the user's own config, which can allow a tool by name.
        command.arg("--pure").env("OPENCODE_CONFIG_CONTENT", config);
        command.arg("run");
    } else {
        command.args(["run", "--standalone", "--archived"]);
    }
    command
        .args(["--agent", AGENT, "--title", "aioptim retro"])
        .args(["--format", "json"])
        .env("OPENCODE_DISABLE_CLAUDE_CODE", "1");
    Ok(())
}

struct Done {
    ok: bool,
    output: String,
    errors: String,
}

/// Runs a command to its end, with `input` on its standard input.
fn finish(mut command: Command, input: String, cancel: &AtomicBool) -> Result<Done, String> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("it doesn't start: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        // A harness that stops early closes it; its error says why.
        thread::spawn(move || stdin.write_all(input.as_bytes()));
    }
    let output = read(child.stdout.take());
    let errors = read(child.stderr.take());
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => return Err(stop(child, &e.to_string())),
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(stop(child, "stopped"));
        }
        if started.elapsed() > TIMEOUT {
            return Err(stop(child, "no answer after 15 minutes"));
        }
        thread::sleep(Duration::from_millis(50));
    };
    let text = |reader: thread::JoinHandle<Vec<u8>>| {
        String::from_utf8_lossy(&reader.join().unwrap_or_default()).into_owned()
    };
    Ok(Done {
        ok: status.success(),
        output: text(output),
        errors: text(errors),
    })
}

fn stop(mut child: Child, why: &str) -> String {
    let _ = child.kill();
    let _ = child.wait();
    why.to_owned()
}

fn read(from: Option<impl Read + Send + 'static>) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = vec![];
        if let Some(from) = from {
            // What was read before an error is still worth showing.
            let _ = from.take(MAX_OUTPUT).read_to_end(&mut bytes);
        }
        bytes
    })
}

/// The last line of what a harness printed, for an error message.
fn last_line(text: &str) -> String {
    // Whole, because half a secret isn't recognised.
    let text = aioptim_core::redact::redact(text);
    let line = text.lines().rev().find(|l| !l.trim().is_empty());
    let line = line.unwrap_or("it printed nothing");
    line.chars().take(300).collect()
}

/// `Ok(None)` when there is no answer.
type Answer = Result<Option<String>, String>;

/// One object, with the answer in `result`. An error has it too, with `is_error`.
fn claude_answer(output: &str) -> Answer {
    let Ok(done) = serde_json::from_str::<Value>(output) else {
        return Ok(None);
    };
    let result = done["result"].as_str().unwrap_or_default();
    if done["is_error"].as_bool() == Some(true) {
        return Err(last_line(result));
    }
    Ok(Some(result.to_owned()).filter(|r| !r.is_empty()))
}

fn events(output: &str) -> impl Iterator<Item = Value> + '_ {
    output.lines().filter_map(|l| serde_json::from_str(l).ok())
}

const USED_A_TOOL: &str = "it used a tool, which a retro may not, so its answer was thrown away";

/// One event a line. The answer is the last message; anything that isn't a message, a thought or a
/// to-do list is a tool.
fn codex_answer(output: &str) -> Answer {
    let mut answer = None;
    for event in events(output) {
        let item = &event["item"];
        match (event["type"].as_str(), item["type"].as_str()) {
            (Some("turn.failed"), _) => {
                return Err(last_line(event["error"]["message"].as_str().unwrap_or("")))
            }
            (_, Some("agent_message")) => answer = item["text"].as_str().map(str::to_owned),
            (_, None | Some("reasoning" | "todo_list" | "error")) => {}
            _ => return Err(USED_A_TOOL.to_owned()),
        }
    }
    Ok(answer)
}

/// One event a line. The answer is the text of all its parts.
fn opencode_answer(output: &str) -> Answer {
    let mut answer = String::new();
    for event in events(output) {
        match event["type"].as_str() {
            Some("tool_use") => return Err(USED_A_TOOL.to_owned()),
            Some("error") => {
                let error = &event["error"];
                let said = [&error["message"], &error["data"]["message"], &error["name"]];
                let said = said.into_iter().find_map(|m| m.as_str());
                return Err(last_line(said.unwrap_or("")));
            }
            Some("text") => answer += event["part"]["text"].as_str().unwrap_or_default(),
            _ => {}
        }
    }
    Ok(Some(answer).filter(|a| !a.is_empty()))
}
