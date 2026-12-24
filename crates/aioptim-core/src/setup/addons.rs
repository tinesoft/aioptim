//! The MCP servers and skills a user set up, where aioptim knows the harness's config.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::model::{estimate_tokens, AddOn, AddOnKind, HarnessId};
use crate::Env;

/// An add-on, and where it is set up.
#[derive(Debug, Clone)]
pub(crate) struct Installed {
    pub add_on: AddOn,
    /// The name as the config has it.
    pub name: String,
    pub file: PathBuf,
    /// For a server, the path of its key in `file`.
    pub key: Vec<String>,
    /// What its name and description cost in every session; for a server, not known.
    pub tokens: Option<u64>,
}

/// Where Claude Code keeps the user's own setup.
pub(crate) fn claude_dir(env: &Env) -> PathBuf {
    env.var("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| env.home().join(".claude"))
}

/// Claude Code's state file, with the user's servers: beside `~/.claude`, but inside a config
/// folder set by a variable.
fn claude_json(env: &Env) -> PathBuf {
    match env.var("CLAUDE_CONFIG_DIR") {
        Some(dir) => Path::new(dir).join(".claude.json"),
        None => env.home().join(".claude.json"),
    }
}

/// The servers set up for one project, or for the user when there is no `root`.
pub(crate) fn servers(env: &Env, root: Option<&Path>, harness: HarnessId) -> Vec<Installed> {
    let keys = |list: &[&str]| list.iter().map(|k| (*k).to_owned()).collect::<Vec<_>>();
    let places: Vec<(PathBuf, Vec<String>)> = match (harness, root) {
        (HarnessId::Cla, None) => vec![(claude_json(env), keys(&["mcpServers"]))],
        (HarnessId::Cla, Some(root)) => vec![
            (root.join(".mcp.json"), keys(&["mcpServers"])),
            (
                claude_json(env),
                keys(&["projects", &root.to_string_lossy(), "mcpServers"]),
            ),
        ],
        (HarnessId::Cdx, None) => {
            let home = env
                .var("CODEX_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| env.home().join(".codex"));
            vec![(home.join("config.toml"), keys(&["mcp_servers"]))]
        }
        (HarnessId::Cdx, Some(root)) => {
            vec![(root.join(".codex/config.toml"), keys(&["mcp_servers"]))]
        }
        (HarnessId::Opc, None) => vec![(
            env.home().join(".config/opencode/opencode.json"),
            keys(&["mcp"]),
        )],
        (HarnessId::Opc, Some(root)) => vec![(root.join("opencode.json"), keys(&["mcp"]))],
        _ => vec![],
    };
    let mut out = vec![];
    for (file, path) in places {
        let Some(config) = read(&file) else { continue };
        let found = path.iter().try_fold(&config, |v, key| v.get(key));
        for (name, server) in found.and_then(Value::as_object).into_iter().flatten() {
            let off = server.get("disabled").and_then(Value::as_bool) == Some(true)
                || server.get("enabled").and_then(Value::as_bool) == Some(false);
            if off {
                continue;
            }
            out.push(Installed {
                add_on: AddOn::new(AddOnKind::Mcp, name),
                name: name.clone(),
                file: file.clone(),
                key: path.iter().chain([name]).cloned().collect(),
                tokens: None,
            });
        }
    }
    out
}

fn read(file: &Path) -> Option<Value> {
    let text = fs::read_to_string(file).ok()?;
    if file.extension().is_some_and(|e| e == "toml") {
        serde_json::to_value(text.parse::<toml::Table>().ok()?).ok()
    } else {
        serde_json::from_str(&text).ok()
    }
}

/// Claude Code's skills, commands and subagents in a `.claude` folder that the model may start
/// by itself. Those of a plugin are the plugin's to change.
pub(crate) fn skills(dir: &Path) -> Vec<Installed> {
    let mut out = vec![];
    let entries = |name: &str| {
        let mut files: Vec<PathBuf> = fs::read_dir(dir.join(name))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        files.sort();
        files
    };
    for folder in entries("skills") {
        out.extend(skill(&folder, folder.join("SKILL.md"), AddOnKind::Skill));
    }
    for (place, kind) in [
        ("commands", AddOnKind::Skill),
        ("agents", AddOnKind::Subagent),
    ] {
        for file in entries(place) {
            if file.extension().is_some_and(|e| e == "md") {
                out.extend(skill(&file, file.clone(), kind));
            }
        }
    }
    out
}

fn skill(named: &Path, file: PathBuf, kind: AddOnKind) -> Option<Installed> {
    let text = fs::read_to_string(&file).ok()?;
    let front = front_matter(&text);
    let value = |key: &str| {
        front.iter().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            (k.trim() == key).then(|| v.trim().trim_matches(['"', '\'']).to_owned())
        })
    };
    if value("disable-model-invocation").as_deref() == Some("true") {
        return None;
    }
    // Only a subagent goes by the name written in its file.
    let stem = named.file_stem()?.to_string_lossy().into_owned();
    let name = match kind {
        AddOnKind::Subagent => value("name").unwrap_or(stem),
        _ => stem,
    };
    // A description can go on over the next lines, indented.
    let described: String = front
        .iter()
        .skip_while(|l| !l.starts_with("description:"))
        .enumerate()
        .take_while(|(n, l)| *n == 0 || l.starts_with([' ', '\t']))
        .map(|(_, l)| l.trim())
        .collect::<Vec<_>>()
        .join(" ");
    Some(Installed {
        add_on: AddOn::new(kind, &name),
        tokens: Some(estimate_tokens(&name) + estimate_tokens(&described)),
        name,
        file,
        key: vec![],
    })
}

fn front_matter(text: &str) -> Vec<&str> {
    let mut lines = text.lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return vec![];
    }
    lines.take_while(|l| l.trim_end() != "---").collect()
}

/// Whether Claude Code's settings already allow a command, for the user or the project.
pub(crate) fn allowed(env: &Env, root: Option<&Path>, command: &str) -> bool {
    let project = root.map(|r| r.join(".claude"));
    let files = [Some(claude_dir(env)), project];
    files
        .iter()
        .flatten()
        .flat_map(|d| [d.join("settings.json"), d.join("settings.local.json")])
        .filter_map(|f| read(&f))
        .any(|settings| {
            settings["permissions"]["allow"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(|rule| rule.strip_prefix("Bash(")?.strip_suffix(')'))
                .map(|rule| rule.trim_end_matches(['*', ':', ' ']))
                .any(|prefix| {
                    command
                        .strip_prefix(prefix)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
                })
        })
}
