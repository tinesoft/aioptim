//! What a project tells its agents: `AGENTS.md`, `CLAUDE.md` and the paths they name.

use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

use crate::model::{estimate_tokens, HarnessId};

/// Folders that tools fill, so a path in them may be missing on purpose.
const GENERATED: &[&str] = &[
    "node_modules",
    "dist",
    "build",
    "out",
    "target",
    "coverage",
    "tmp",
    "vendor",
    "venv",
    "__pycache__",
];

/// Extensions that make a word a file even when its folder is gone.
const FILE_TYPES: &[&str] = &[
    "md", "mdx", "txt", "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "json", "jsonc", "toml",
    "yml", "yaml", "py", "go", "java", "kt", "swift", "rb", "php", "c", "h", "cpp", "cs", "css",
    "scss", "html", "vue", "svelte", "sql", "sh", "ps1", "tf", "proto", "graphql",
];

/// The agent files a harness loads in every session of a project.
pub(crate) fn loaded_files(root: &Path, harness: HarnessId) -> Vec<PathBuf> {
    let exists = |name: &str| Some(root.join(name)).filter(|p| p.is_file());
    match harness {
        // Claude Code reads CLAUDE.md, and AGENTS.md when it is imported.
        HarnessId::Cla => {
            let mut files: Vec<PathBuf> = ["CLAUDE.md", ".claude/CLAUDE.md"]
                .into_iter()
                .filter_map(exists)
                .collect();
            let imported = files.iter().any(|f| {
                fs::read_to_string(f).is_ok_and(|t| {
                    t.lines().any(|l| {
                        matches!(l.trim(), "@AGENTS.md" | "@./AGENTS.md" | "@../AGENTS.md")
                    })
                })
            });
            if imported {
                files.extend(exists("AGENTS.md"));
            }
            files
        }
        _ => exists("AGENTS.md").into_iter().collect(),
    }
}

/// Where a new shared instruction goes: the file the repo already uses. `AGENTS.md` when there
/// are several, or none.
pub(crate) fn instructions_file(root: &Path) -> &'static str {
    let has = |name: &str| root.join(name).is_file();
    if !has("AGENTS.md") && has("CLAUDE.md") {
        "CLAUDE.md"
    } else {
        "AGENTS.md"
    }
}

/// A line of an agent file that names a path that doesn't exist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StaleLine {
    pub number: usize,
    pub text: String,
    /// The line with every path corrected, when each has exactly one file of that name.
    pub corrected: Option<String>,
    pub paths: Vec<String>,
}

impl StaleLine {
    pub fn tokens(&self) -> u64 {
        estimate_tokens(&self.text)
    }
}

/// Finds a project's files by name, reading the folder tree at most once.
#[derive(Default)]
pub(crate) struct FileIndex {
    by_name: Option<HashMap<String, Vec<PathBuf>>>,
}

impl FileIndex {
    /// Enough for a large repo; more would make one finding slow.
    const MAX_FILES: usize = 50_000;

    /// The only path in the project with this file name.
    fn only(&mut self, root: &Path, name: &str) -> Option<PathBuf> {
        let index = self.by_name.get_or_insert_with(|| FileIndex::walk(root));
        match index.get(name).map(Vec::as_slice) {
            Some([one]) => Some(one.clone()),
            _ => None,
        }
    }

    fn walk(root: &Path) -> HashMap<String, Vec<PathBuf>> {
        let mut out: HashMap<String, Vec<PathBuf>> = HashMap::new();
        let mut dirs = vec![root.to_path_buf()];
        let mut seen = 0;
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
                seen += 1;
                if seen > FileIndex::MAX_FILES {
                    // An incomplete index could call a name unique when it isn't.
                    return HashMap::new();
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                // `file_type` doesn't follow links, so a link can't loop.
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    if !name.starts_with('.') && !GENERATED.contains(&name.as_str()) {
                        dirs.push(entry.path());
                    }
                } else if let Ok(rel) = entry.path().strip_prefix(root) {
                    out.entry(name).or_default().push(rel.to_path_buf());
                }
            }
        }
        out
    }
}

/// The lines of `file` that name a missing path.
pub(crate) fn stale_lines(root: &Path, file: &Path, index: &mut FileIndex) -> Vec<StaleLine> {
    static NAMED: OnceLock<Regex> = OnceLock::new();
    let named =
        NAMED.get_or_init(|| Regex::new(r"`([^`\n]+)`|\]\(([^)\s]+)\)").expect("a valid pattern"));
    let Ok(text) = fs::read_to_string(file) else {
        return vec![];
    };
    let mut out = vec![];
    let mut fenced = false;
    for (n, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        // An example, or a file the agent is told to create.
        if fenced {
            continue;
        }
        let mut corrected = Some(line.to_owned());
        let mut paths = vec![];
        for m in named.captures_iter(line) {
            let raw = m.get(1).or(m.get(2)).map_or("", |g| g.as_str());
            let Some(path) = missing(root, file, raw) else {
                continue;
            };
            let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
            let found = (!path.ends_with('/'))
                .then(|| index.only(root, name))
                .flatten()
                .map(|p| p.to_string_lossy().replace('\\', "/"));
            corrected = corrected.zip(found).map(|(l, new)| l.replace(&path, &new));
            paths.push(path);
        }
        if !paths.is_empty() {
            out.push(StaleLine {
                number: n + 1,
                text: line.to_owned(),
                corrected,
                paths,
            });
        }
    }
    out
}

/// `raw` as a path of the project, when it is one and nothing is there.
fn missing(root: &Path, file: &Path, raw: &str) -> Option<String> {
    let path = raw.split('#').next()?.trim();
    // `src/main.rs:12` names a line.
    let path = match path.split_once(':') {
        Some((p, line))
            if line
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b':' || b == b'-') =>
        {
            p
        }
        Some(_) => return None,
        None => path,
    };
    let path = path.strip_prefix("./").unwrap_or(path);
    if !path.contains('/')
        || path.starts_with(['/', '~', '@', '-', '$'])
        || path.contains("..")
        || path.contains(|c: char| c.is_whitespace() || "*<>{}[]()$|&;=,…\\\"'!?%".contains(c))
    {
        return None;
    }
    let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    if parts.len() < 2 && !path.ends_with('/') || parts.iter().any(|p| GENERATED.contains(p)) {
        return None;
    }
    if !Path::new(path)
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }
    let beside = file.parent().unwrap_or(root);
    if root.join(path).exists() || beside.join(path).exists() {
        return None;
    }
    // `tinesoft/aigrep`, `feat/login` and `text/html` look like paths too: ask for a file
    // extension, or a first folder that is there.
    let known_type = parts
        .last()
        .and_then(|name| name.rsplit_once('.'))
        .is_some_and(|(stem, ext)| !stem.is_empty() && FILE_TYPES.contains(&ext));
    let known_folder = parts.len() > 1 && root.join(parts[0]).is_dir();
    (known_type || known_folder).then(|| path.to_owned())
}
