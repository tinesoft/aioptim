//! Where a project can run one more check, in the setups aioptim knows how to write: husky, a
//! shared hooks folder, pre-commit, npm scripts, Make and GitHub Actions.

use std::fs;
use std::path::Path;

use serde_json::Value;

use super::guardrails::{is_ci, says, Guardrails};
use crate::fix::Change;

/// The changes that add commands to a hook or a CI job.
pub(crate) struct Added {
    pub edits: Vec<(String, Change)>,
    /// What to know about it, as a sentence.
    pub note: Option<String>,
}

impl Added {
    fn one(file: &str, change: Change) -> Added {
        Added {
            edits: vec![(file.to_owned(), change)],
            note: None,
        }
    }
}

/// Scripts whose job is to run the others.
const ALL_CHECKS: &[&str] = &[
    "check",
    "checks",
    "verify",
    "validate",
    "precommit",
    "pre-commit",
    "ci",
];

/// Runs `commands` before each commit. `None` when no setup it knows is there.
pub(crate) fn on_commit(root: &Path, rails: &Guardrails, commands: &[String]) -> Option<Added> {
    if root.join(".husky").is_dir() {
        return hook_file(root, ".husky/pre-commit", commands);
    }
    if root.join(PRE_COMMIT).is_file() {
        return pre_commit(root, commands);
    }
    package_hook(root, commands)
        .or_else(|| script(root, rails, commands, false))
        .or_else(|| {
            let files = [".githooks/pre-commit", "githooks/pre-commit"];
            let file = files.into_iter().find(|f| root.join(f).is_file())?;
            hook_file(root, file, commands)
        })
}

/// Runs `commands` in a CI job that is there already.
pub(crate) fn in_ci(root: &Path, rails: &Guardrails, commands: &[String]) -> Option<Added> {
    script(root, rails, commands, true).or_else(|| workflow(rails, commands))
}

fn hook_file(root: &Path, file: &str, commands: &[String]) -> Option<Added> {
    let text = fs::read_to_string(root.join(file)).unwrap_or_default();
    let first = text.lines().next().unwrap_or_default();
    let shell = !first.starts_with("#!") || first.contains("sh");
    let leaves = |l: &str| l.starts_with("exit") || l.starts_with("exec ");
    // husky stops at the first command that fails. Another hook only does when it says so.
    let stops = file.starts_with(".husky/")
        || first.ends_with(" -e")
        || text.lines().any(|l| l.trim().starts_with("set -e"));
    (shell && stops && !text.lines().any(leaves)).then(|| {
        let lines = commands.to_vec();
        Added::one(file, Change::Append { lines })
    })
}

const PRE_COMMIT: &str = ".pre-commit-config.yaml";

/// A local hook for each command, at the end of the `repos:` list.
fn pre_commit(root: &Path, commands: &[String]) -> Option<Added> {
    let text = fs::read_to_string(root.join(PRE_COMMIT)).ok()?;
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.iter().position(|l| l.trim_end() == "repos:")?;
    let list = List::after(&lines, start)?;
    let pad = " ".repeat(list.indent);
    let mut new = vec![format!("{pad}- repo: local"), format!("{pad}  hooks:")];
    for command in commands {
        let id: Vec<&str> = command
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty() && !matches!(*w, "npm" | "pnpm" | "yarn" | "bun" | "run"))
            .take(3)
            .collect();
        new.extend([
            format!("{pad}    - id: {}", id.join("-")),
            format!("{pad}      name: {}", yaml(command)),
            format!("{pad}      entry: {}", yaml(command)),
            format!("{pad}      language: system"),
            format!("{pad}      pass_filenames: false"),
        ]);
    }
    let mut added = Added::one(PRE_COMMIT, insert_after(&lines, list.last, new));
    if !root.join(".git/hooks/pre-commit").is_file() {
        added.note = Some("Run `pre-commit install` once, if you haven't.".to_owned());
    }
    Some(added)
}

/// A hook that a tool reads from `package.json`.
fn package_hook(root: &Path, commands: &[String]) -> Option<Added> {
    let package: Value =
        serde_json::from_str(&fs::read_to_string(root.join("package.json")).ok()?).ok()?;
    let places: [&[&str]; 3] = [&["simple-git-hooks"], &["husky", "hooks"], &["gitHooks"]];
    let place = places.into_iter().find(|keys| {
        let found = keys.iter().try_fold(&package, |v, k| v.get(k));
        found.is_some_and(Value::is_object)
    })?;
    let hooks = place.iter().fold(&package, |v, k| &v[k]);
    let old = match &hooks["pre-commit"] {
        Value::Null => None,
        Value::String(command) => Some(command.clone()),
        _ => return None,
    };
    let path = place.iter().chain(&["pre-commit"]);
    let mut added = Added::one(
        "package.json",
        Change::SetKey {
            path: path.map(|k| (*k).to_owned()).collect(),
            value: chain(old, commands),
        },
    );
    if place[0] == "simple-git-hooks" {
        added.note = Some("Then run `npx simple-git-hooks`, which installs it.".to_owned());
    }
    Some(added)
}

fn chain(old: Option<String>, commands: &[String]) -> String {
    let all: Vec<String> = old.into_iter().chain(commands.iter().cloned()).collect();
    all.join(" && ")
}

/// Adds the commands to a script that runs the checks, when a hook (or a CI job) runs it.
fn script(root: &Path, rails: &Guardrails, commands: &[String], ci: bool) -> Option<Added> {
    let (name, script, guard) = ALL_CHECKS.iter().find_map(|name| {
        let script = rails.scripts.get(*name)?;
        // `npm run check` and `npm check` are the same to pnpm and yarn.
        let tool = script.run.split(' ').next()?;
        let guard = rails.guards.iter().find(|g| {
            is_ci(&g.file) == ci
                && !g.file.starts_with(".claude/")
                && g.commands
                    .iter()
                    .any(|(_, c)| says(c, tool) && says(c, name))
        })?;
        Some((*name, script, guard))
    })?;
    let (file, change) = match script.run.split(' ').next()? {
        tool @ ("make" | "just") => {
            let file = if tool == "make" {
                "Makefile"
            } else {
                "justfile"
            };
            (
                file,
                target(&fs::read_to_string(root.join(file)).ok()?, name, commands)?,
            )
        }
        _ => {
            let path = vec!["scripts".to_owned(), name.to_owned()];
            let value = chain(Some(script.body.clone()), commands);
            ("package.json", Change::SetKey { path, value })
        }
    };
    Some(Added {
        note: Some(format!("`{}` runs in {}.", script.run, guard.file)),
        ..Added::one(file, change)
    })
}

/// Adds the commands to a target: as what it needs when they are targets too, else at the end
/// of its recipe.
fn target(text: &str, name: &str, commands: &[String]) -> Option<Change> {
    let lines: Vec<&str> = text.lines().collect();
    let at = lines.iter().position(|l| {
        l.strip_prefix(name)
            .is_some_and(|rest| rest.trim_start().starts_with(':'))
    })?;
    if lines[at].ends_with('\\') || lines[at].contains(';') {
        return None;
    }
    let targets: Option<Vec<&str>> = commands
        .iter()
        .map(|c| c.strip_prefix("make ").or(c.strip_prefix("just ")))
        .collect();
    if let Some(targets) = targets {
        let (line, comment) = match lines[at].split_once('#') {
            Some((line, comment)) => (line, format!(" #{comment}")),
            None => (lines[at], String::new()),
        };
        let new = format!("{} {}{comment}", line.trim_end(), targets.join(" "));
        return Some(Change::ReplaceLines {
            first: at + 1,
            old: vec![lines[at].to_owned()],
            new: vec![new],
        });
    }
    let recipe = |l: &&&str| l.starts_with(['\t', ' ']) && !l.trim().is_empty();
    let count = lines[at + 1..].iter().take_while(recipe).count();
    let last = at + count;
    if lines[last].ends_with('\\') {
        return None;
    }
    let pad = match count {
        0 => "\t",
        _ => &lines[last][..lines[last].len() - lines[last].trim_start().len()],
    };
    let new = commands.iter().map(|c| format!("{pad}{c}")).collect();
    Some(insert_after(&lines, last, new))
}

/// One more step for each command, in a job that already runs the same tool: what the tool needs
/// is set up there.
fn workflow(rails: &Guardrails, commands: &[String]) -> Option<Added> {
    let tool = |c: &str| match c.split_whitespace().next().unwrap_or_default() {
        "npm" | "pnpm" | "yarn" | "bun" | "npx" | "node" => "node".to_owned(),
        other => other.to_owned(),
    };
    let wanted = tool(commands.first()?);
    if commands.iter().any(|c| tool(c) != wanted) {
        return None;
    }
    for guard in &rails.guards {
        let checks = guard.text.contains("pull_request") || guard.text.contains("push");
        let elsewhere = guard.text.contains("working-directory");
        if !guard.file.starts_with(".github/workflows/") || !checks || elsewhere {
            continue;
        }
        let lines: Vec<&str> = guard.text.lines().collect();
        let steps = (0..lines.len()).filter(|n| lines[*n].trim() == "steps:");
        for list in steps.filter_map(|n| List::after(&lines, n)) {
            // Lines are numbered from 1.
            let mut inside = (guard.commands.iter())
                .filter(|(n, _)| (list.first + 1..=list.last + 1).contains(n));
            if !inside.any(|(_, c)| tool(c) == wanted) {
                continue;
            }
            let pad = " ".repeat(list.indent);
            let new = commands
                .iter()
                .map(|c| format!("{pad}- run: {}", yaml(c)))
                .collect();
            let change = insert_after(&lines, list.last, new);
            return Some(Added::one(&guard.file, change));
        }
    }
    None
}

/// The items of a YAML list, by their lines, from 0.
struct List {
    indent: usize,
    first: usize,
    last: usize,
}

impl List {
    /// The list under the key on line `key`.
    fn after(lines: &[&str], key: usize) -> Option<List> {
        let indent = |l: &str| l.len() - l.trim_start().len();
        let filled = |n: &usize| {
            let line = lines[*n].trim();
            !line.is_empty() && !line.starts_with('#')
        };
        let first = (key + 1..lines.len()).find(filled)?;
        let item = indent(lines[first]);
        if !lines[first].trim_start().starts_with("- ") || item < indent(lines[key]) {
            return None;
        }
        let last = (first..lines.len())
            .filter(filled)
            .take_while(|n| {
                let at = indent(lines[*n]);
                at > item || at == item && lines[*n].trim_start().starts_with("- ")
            })
            .last()?;
        Some(List {
            indent: item,
            first,
            last,
        })
    }
}

fn insert_after(lines: &[&str], at: usize, new: Vec<String>) -> Change {
    let old = lines[at].to_owned();
    Change::ReplaceLines {
        first: at + 1,
        new: [vec![old.clone()], new].concat(),
        old: vec![old],
    }
}

/// A command as a YAML value, quoted when it would mean something else.
fn yaml(text: &str) -> String {
    let plain = text.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '.')
        && !text.contains(": ")
        && !text.contains(" #")
        && !text.ends_with(':');
    if plain {
        text.to_owned()
    } else {
        Value::from(text).to_string()
    }
}
