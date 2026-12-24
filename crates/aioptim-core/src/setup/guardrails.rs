//! Scripts, Git hooks and CI jobs: what a project can check, and what it checks by itself.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

use super::{FileIndex, GENERATED};
use crate::command;

/// A hook or a CI file: something that runs without anybody asking.
#[derive(Debug, Clone)]
pub(crate) struct Guard {
    /// Relative to the project.
    pub file: String,
    pub text: String,
    /// The commands it runs, with their line numbers, from 1.
    pub commands: Vec<(usize, String)>,
}

#[derive(Debug, Default)]
pub(crate) struct Guardrails {
    /// The scripts of `package.json`, and the targets of a Makefile or justfile: how to run
    /// each, and what it runs.
    pub scripts: BTreeMap<String, Script>,
    pub guards: Vec<Guard>,
    /// How to run a package script, such as `pnpm`.
    pub runner: &'static str,
}

#[derive(Debug, Clone)]
pub(crate) struct Script {
    pub run: String,
    pub body: String,
}

const CI_FILES: &[&str] = &[
    ".gitlab-ci.yml",
    ".circleci/config.yml",
    "azure-pipelines.yml",
    "bitbucket-pipelines.yml",
    "Jenkinsfile",
    ".travis.yml",
    ".drone.yml",
    ".woodpecker.yml",
    "appveyor.yml",
    "cloudbuild.yaml",
    ".pre-commit-config.yaml",
    "lefthook.yml",
    ".lefthook.yml",
    "lefthook.yaml",
    ".lintstagedrc",
    ".lintstagedrc.json",
    ".lintstagedrc.js",
    ".lintstagedrc.mjs",
    "lint-staged.config.js",
    "lint-staged.config.mjs",
    ".overcommit.yml",
];
const HOOK_FOLDERS: &[&str] = &[".husky", ".githooks", "githooks", ".git/hooks"];
const CI_FOLDERS: &[&str] = &[
    ".github/workflows",
    ".buildkite",
    ".woodpecker",
    ".gitea/workflows",
];

pub(crate) fn read(root: &Path) -> Guardrails {
    let mut out = Guardrails {
        runner: runner(root),
        ..Guardrails::default()
    };
    let package: Value = fs::read_to_string(root.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    for (name, body) in package["scripts"].as_object().into_iter().flatten() {
        let body = body.as_str().unwrap_or_default().to_owned();
        let run = if out.runner == "npm" {
            format!("npm run {name}")
        } else {
            format!("{} {name}", out.runner)
        };
        out.scripts.insert(name.clone(), Script { run, body });
    }
    for (file, run) in [("Makefile", "make"), ("justfile", "just")] {
        for (name, body) in targets(&root.join(file)) {
            let run = format!("{run} {name}");
            out.scripts.entry(name).or_insert(Script { run, body });
        }
    }
    let mut files: Vec<String> = CI_FILES.iter().map(|f| (*f).to_owned()).collect();
    for folder in HOOK_FOLDERS.iter().chain(CI_FOLDERS) {
        let mut names: Vec<String> = fs::read_dir(root.join(folder))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.ends_with(".sample") && n != ".gitignore")
            .collect();
        names.sort();
        files.extend(names.into_iter().map(|n| format!("{folder}/{n}")));
    }
    for file in files {
        if let Ok(text) = fs::read_to_string(root.join(&file)) {
            out.guards.push(Guard {
                commands: commands(&file, &text),
                file,
                text,
            });
        }
    }
    // Hooks set up inside package.json.
    for key in [
        "husky",
        "simple-git-hooks",
        "lint-staged",
        "gitHooks",
        "pre-commit",
    ] {
        if let Some(config) = package.get(key) {
            out.guards.push(Guard {
                file: "package.json".to_owned(),
                text: config.to_string(),
                commands: vec![],
            });
        }
    }
    for file in [".claude/settings.json", ".claude/settings.local.json"] {
        let Ok(text) = fs::read_to_string(root.join(file)) else {
            continue;
        };
        let settings: Value = serde_json::from_str(&text).unwrap_or_default();
        let mut found = vec![];
        hook_commands(&settings["hooks"], &mut found);
        if found.is_empty() {
            continue;
        }
        let line_of = |command: &str| {
            let quoted = Value::from(command).to_string();
            text.lines()
                .position(|l| l.contains(&quoted))
                .map_or(1, |n| n + 1)
        };
        out.guards.push(Guard {
            file: file.to_owned(),
            commands: found.iter().map(|c| (line_of(c), c.clone())).collect(),
            text: found.join("\n"),
        });
    }
    out
}

fn runner(root: &Path) -> &'static str {
    let has = |f: &str| root.join(f).is_file();
    if has("pnpm-lock.yaml") {
        "pnpm"
    } else if has("yarn.lock") {
        "yarn"
    } else if has("bun.lock") || has("bun.lockb") {
        "bun run"
    } else {
        "npm"
    }
}

/// The targets of a Makefile, and their commands.
fn targets(file: &Path) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for line in fs::read_to_string(file).unwrap_or_default().lines() {
        if line.starts_with([' ', '\t']) {
            if let Some((_, body)) = out.last_mut() {
                body.push_str(line.trim());
                body.push('\n');
            }
        } else if let Some((name, needs)) = line.split_once(':') {
            let name = name.trim();
            let plain = |c: char| c.is_ascii_alphanumeric() || "-_".contains(c);
            if !name.is_empty() && name.chars().all(plain) && !needs.starts_with('=') {
                out.push((name.to_owned(), format!("{needs}\n")));
            }
        }
    }
    out
}

fn hook_commands(hooks: &Value, out: &mut Vec<String>) {
    match hooks {
        Value::Object(map) => {
            if let Some(command) = map.get("command").and_then(Value::as_str) {
                out.push(command.to_owned());
            }
            map.values().for_each(|v| hook_commands(v, out));
        }
        Value::Array(list) => list.iter().for_each(|v| hook_commands(v, out)),
        _ => {}
    }
}

/// The shell lines of a hook, or of the `run:` steps of a workflow.
fn commands(file: &str, text: &str) -> Vec<(usize, String)> {
    let hook = HOOK_FOLDERS.iter().any(|f| file.starts_with(f));
    let workflow = CI_FOLDERS.iter().any(|f| file.starts_with(f));
    let numbered = text.lines().enumerate().map(|(n, l)| (n + 1, l));
    if hook {
        let shell =
            !text.starts_with("#!") || text.lines().next().is_some_and(|l| l.ends_with("sh"));
        return numbered
            .filter(|(_, l)| shell && !l.trim_start().starts_with('#'))
            .map(|(n, l)| (n, l.trim().to_owned()))
            .collect();
    }
    if !workflow {
        return vec![];
    }
    let mut out = vec![];
    // How far a `run: |` is indented, while in its block.
    let mut block: Option<usize> = None;
    for (n, line) in numbered {
        let indent = line.len() - line.trim_start().len();
        if let Some(outer) = block {
            if line.trim().is_empty() || indent > outer {
                out.push((n, line.trim().to_owned()));
                continue;
            }
            block = None;
        }
        let key = line.trim_start().trim_start_matches("- ");
        if let Some(run) = key.strip_prefix("run:") {
            let run = run.trim();
            if run.starts_with(['|', '>']) {
                block = Some(line.len() - key.len());
            } else {
                out.push((n, run.trim_matches(['"', '\'']).to_owned()));
            }
        }
    }
    out
}

/// A script that checks the code, by its name: a lint or type check, or tests.
fn checks(name: &str) -> Option<bool> {
    let quick = matches!(
        name,
        "lint"
            | "typecheck"
            | "type-check"
            | "types"
            | "check-types"
            | "check:types"
            | "tsc"
            | "format:check"
            | "lint:check"
            | "fmt-check"
            | "clippy"
    );
    let slow = matches!(name, "test" | "tests" | "test:unit" | "unit" | "test-unit");
    (quick || slow).then_some(quick)
}

impl Guardrails {
    /// The checks that no hook and no CI job runs, and whether each is quick enough for a
    /// commit. Anything that may run one counts: its name or its tool in a hook or CI file.
    pub fn unguarded(&self) -> Vec<(String, bool)> {
        let (text, added) = self.runs(|_| true);
        self.scripts
            .iter()
            .filter(|(name, _)| !added.contains(*name))
            .filter_map(|(name, script)| {
                let quick = checks(name)?;
                let tool = script.body.split_whitespace().next().unwrap_or("");
                // What `npm init` writes.
                let placeholder = script.body.contains("no test specified");
                (!placeholder && !tool.is_empty() && !says(&text, tool))
                    .then(|| (name.clone(), quick))
            })
            .collect()
    }

    /// The text of some guards and of the scripts they run, and the names of those scripts.
    fn runs(&self, which: impl Fn(&Guard) -> bool) -> (String, BTreeSet<String>) {
        let mut text: String = self
            .guards
            .iter()
            .filter(|g| which(g))
            .flat_map(|g| [g.text.as_str(), "\n"])
            .collect();
        // A guard can run a script that runs others.
        let mut added = BTreeSet::new();
        loop {
            let more: Vec<_> = self
                .scripts
                .iter()
                .filter(|(name, _)| !added.contains(*name) && says(&text, name))
                .collect();
            if more.is_empty() {
                break;
            }
            for (name, script) in more {
                added.insert(name.clone());
                text.push('\n');
                text.push_str(&script.body);
            }
        }
        (text, added)
    }

    /// Whether a Git hook already runs this check.
    pub fn on_commit(&self, check: &str) -> bool {
        let word = check.split(' ').next_back().unwrap_or(check);
        let (text, _) = self.runs(|g| !is_ci(&g.file) && !g.file.starts_with(".claude/"));
        says(&text, word)
    }

    /// What a hook or CI job calls that isn't there.
    pub fn broken(&self, root: &Path, index: &mut FileIndex) -> Vec<Broken> {
        let mut out = vec![];
        for guard in &self.guards {
            // From another folder, a relative path means something else.
            let moves = guard.text.contains("working-directory")
                || guard.commands.iter().any(|(_, c)| c.contains("cd "));
            for (line, command) in &guard.commands {
                for call in calls(command) {
                    let missing = match &call {
                        Call::Script(name) => {
                            !moves
                                && root.join("package.json").is_file()
                                && !self.scripts.contains_key(name)
                                && !index.any_script(root, name)
                        }
                        Call::File(path) => {
                            !(root.join(path).exists() || moves && index.has_end(root, path))
                        }
                    };
                    if !missing {
                        continue;
                    }
                    let (name, moved) = match call {
                        Call::Script(name) => (name, None),
                        Call::File(path) => {
                            let end = path.rsplit('/').next().unwrap_or(&path);
                            let moved = index.only(root, end);
                            (path, moved.map(|p| p.to_string_lossy().replace('\\', "/")))
                        }
                    };
                    out.push(Broken {
                        file: guard.file.clone(),
                        line: *line,
                        name,
                        moved,
                    });
                }
            }
        }
        out
    }
}

/// Whether a guard is a CI job, and not a hook.
pub(crate) fn is_ci(file: &str) -> bool {
    CI_FOLDERS.iter().any(|f| file.starts_with(f)) || file.ends_with("ci.yml")
}

/// A call to something missing.
#[derive(Debug, Clone)]
pub(crate) struct Broken {
    pub file: String,
    pub line: usize,
    /// The script or file it calls.
    pub name: String,
    /// The only file of that name in the project.
    pub moved: Option<String>,
}

enum Call {
    Script(String),
    File(String),
}

/// `word` on its own in `text`: `lint` in `nx lint` and `-t lint`, not in `lint-staged`.
pub(crate) fn says(text: &str, word: &str) -> bool {
    let inner = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    text.match_indices(word)
        .any(|(at, _)| !text[..at].ends_with(inner) && !text[at + word.len()..].starts_with(inner))
}

fn calls(command: &str) -> Vec<Call> {
    static SCRIPT: OnceLock<Regex> = OnceLock::new();
    let script = SCRIPT.get_or_init(|| {
        Regex::new(r"\b(?:npm|pnpm|yarn|bun) run ([A-Za-z0-9:_.-]+)").expect("a valid pattern")
    });
    // It says itself that the script or file may be missing.
    if command.contains("--if-present") || command.contains(" -f ") || command.contains(" -x ") {
        return vec![];
    }
    let mut out: Vec<Call> = script
        .captures_iter(command)
        .filter(|c| c[1].starts_with(|c: char| c.is_ascii_alphanumeric()))
        .map(|c| Call::Script(c[1].to_owned()))
        .collect();
    let command = command
        .replace("$CLAUDE_PROJECT_DIR/", "")
        .replace("${CLAUDE_PROJECT_DIR}/", "");
    for path in command::scripts(&command) {
        let known = path.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext,
                "sh" | "js" | "mjs" | "cjs" | "ts" | "py" | "rb" | "ps1"
            )
        });
        if known && path.contains('/') && !path.split('/').any(|p| GENERATED.contains(&p)) {
            out.push(Call::File(path));
        }
    }
    out
}
