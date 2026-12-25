//! Harness adapters: one per harness, behind a small trait. An adapter only reads: it never
//! writes to, locks or migrates a harness's store.

use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::model::{HarnessId, Session};
use crate::Env;

mod aider;
mod antigravity;
mod claude_code;
mod cline;
mod codex;
mod common;
mod continue_dev;
mod copilot_cli;
mod copilot_vscode;
mod cursor;
mod devin;
mod events;
mod factory_droid;
mod goose;
mod grok_build;
mod kilo_code;
mod kiro;
mod opencode;
mod qwen;
mod snapshot;
mod tasks;
mod vibe;
mod zed;

pub(crate) use snapshot::sweep;
use snapshot::{sidecar, NoSnapshot, Snapshot};

/// One file of a harness's store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreFile {
    pub path: PathBuf,
    /// A SQLite database, which holds many sessions and is read from a snapshot copy.
    pub sqlite: bool,
    /// Files that hold more about the same session.
    pub beside: Vec<PathBuf>,
}

impl StoreFile {
    pub fn file(path: PathBuf) -> Self {
        StoreFile {
            path,
            sqlite: false,
            beside: vec![],
        }
    }

    /// With the files that hold more about it: a change there is a change of the session.
    pub fn with(self, beside: Vec<PathBuf>) -> Self {
        StoreFile { beside, ..self }
    }

    pub fn sqlite(path: PathBuf) -> Self {
        StoreFile {
            path,
            sqlite: true,
            beside: vec![],
        }
    }

    /// A store file known only by its path.
    pub fn at(path: PathBuf) -> Self {
        let mut head = [0; 16];
        let sqlite = File::open(&path)
            .and_then(|mut f| f.read_exact(&mut head))
            .is_ok()
            && &head == b"SQLite format 3\0";
        StoreFile {
            path,
            sqlite,
            beside: vec![],
        }
    }

    /// The files whose size and time say whether it changed. A database's latest writes can be in
    /// its `-wal` file alone.
    pub fn parts(&self) -> Vec<PathBuf> {
        let mut parts = vec![self.path.clone()];
        if self.sqlite {
            parts.push(sidecar(&self.path, "-wal"));
        }
        parts.extend(self.beside.iter().cloned());
        parts
    }

    /// Makes it ready to read: a database is copied into a new folder under `temp` first.
    pub fn open(&self, temp: &Path) -> Opened {
        let snapshot = self.sqlite.then(|| Snapshot::take(&self.path, temp));
        Opened {
            file: self.clone(),
            snapshot,
        }
    }
}

/// A store file that is safe to read. A snapshot copy is deleted when it drops.
pub(crate) struct Opened {
    file: StoreFile,
    snapshot: Option<Result<Snapshot, NoSnapshot>>,
}

impl Opened {
    /// Reads the sessions in it: all of them, or only those with these ids.
    pub fn read(&self, adapter: &dyn Adapter, only: Option<&HashSet<&str>>) -> ReadFile {
        let from = match &self.snapshot {
            None => &self.file.path,
            Some(Ok(copy)) => copy.db(),
            Some(Err(NoSnapshot::Skipped(why))) => {
                return ReadFile {
                    sessions: vec![],
                    warnings: vec![AdapterWarning::StoreSkipped { why: why.clone() }],
                }
            }
            Some(Err(NoSnapshot::Failed(e))) => {
                return ReadFile::unreadable(&self.file.path, format!("snapshot copy failed: {e}"))
            }
        };
        let mut out = adapter.read(&self.file, from, only);
        if let Some(ids) = only {
            out.sessions.retain(|s| ids.contains(s.key.id.as_str()));
        }
        out
    }
}

/// Something an adapter could not read, reported in Sources instead of failing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AdapterWarning {
    ParseErrors {
        count: u32,
        first: String,
    },
    StoreUnreadable {
        path: PathBuf,
        why: String,
    },
    UnknownFormat {
        what: String,
    },
    /// A database that would take too long or too much disk space to copy.
    StoreSkipped {
        why: String,
    },
}

/// What an adapter read from one store file.
#[derive(Debug, Default)]
pub(crate) struct ReadFile {
    pub sessions: Vec<Session>,
    pub warnings: Vec<AdapterWarning>,
}

impl ReadFile {
    fn unreadable(path: &Path, why: String) -> Self {
        ReadFile {
            sessions: vec![],
            warnings: vec![AdapterWarning::StoreUnreadable {
                path: path.to_path_buf(),
                why,
            }],
        }
    }
}

/// Finds and reads one harness's stores. Adapters only see the injected `Env`.
pub(crate) trait Adapter: Sync {
    fn harness(&self) -> HarnessId;
    /// Where the harness keeps its sessions.
    fn stores(&self, env: &Env) -> Vec<PathBuf>;
    /// The store files to read, in a stable order.
    fn discover(&self, env: &Env) -> Vec<StoreFile>;
    /// The store files in these projects, for a harness that keeps its sessions in the project.
    fn in_projects(&self, _: &Env, _projects: &[PathBuf]) -> Vec<StoreFile> {
        vec![]
    }
    /// Reads one store file from `from`: the file itself, or its snapshot copy. A bad record is
    /// skipped and counted, never fatal. Of a store with many sessions, it may read `only` some.
    fn read(&self, file: &StoreFile, from: &Path, only: Option<&HashSet<&str>>) -> ReadFile;
}

static REGISTRY: &[&dyn Adapter] = &[
    &claude_code::ClaudeCode,
    &codex::Codex,
    &opencode::OPENCODE,
    &kilo_code::KiloCode,
    &cline::Cline,
    &goose::Goose,
    &zed::Zed,
    &qwen::QwenCode,
    &factory_droid::FactoryDroid,
    &continue_dev::Continue,
    &vibe::Vibe,
    &cursor::Cursor,
    &copilot_vscode::CopilotVsCode,
    &copilot_cli::CopilotCli,
    &antigravity::Antigravity,
    &kiro::Kiro,
    &grok_build::GrokBuild,
    &aider::Aider,
    &devin::Devin,
];

pub(crate) fn registry() -> &'static [&'static dyn Adapter] {
    REGISTRY
}

pub(crate) fn adapter(harness: HarnessId) -> Option<&'static dyn Adapter> {
    REGISTRY.iter().copied().find(|a| a.harness() == harness)
}
