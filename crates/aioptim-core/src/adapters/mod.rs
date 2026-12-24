//! Harness adapters: one per harness, behind a small trait. An adapter only reads: it never
//! writes to, locks or migrates a harness's store.

use std::path::PathBuf;

use serde::Serialize;

use crate::model::{HarnessId, Session};
use crate::Env;

mod claude_code;

/// One file of a harness's store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreFile {
    pub path: PathBuf,
}

/// Something an adapter could not read, reported in Sources instead of failing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AdapterWarning {
    ParseErrors { count: u32, first: String },
    StoreUnreadable { path: PathBuf, why: String },
}

/// What an adapter read from one store file.
#[derive(Debug, Default)]
pub(crate) struct ReadFile {
    pub sessions: Vec<Session>,
    pub warnings: Vec<AdapterWarning>,
}

/// Finds and reads one harness's stores. Adapters only see the injected `Env`.
pub(crate) trait Adapter: Sync {
    fn harness(&self) -> HarnessId;
    /// Where the harness keeps its sessions.
    fn stores(&self, env: &Env) -> Vec<PathBuf>;
    /// The store files to read, in a stable order.
    fn discover(&self, env: &Env) -> Vec<StoreFile>;
    /// Reads one store file. A bad record is skipped and counted, never fatal.
    fn read(&self, file: &StoreFile) -> ReadFile;
}

static REGISTRY: &[&dyn Adapter] = &[&claude_code::ClaudeCode];

pub(crate) fn registry() -> &'static [&'static dyn Adapter] {
    REGISTRY
}

pub(crate) fn adapter(harness: HarnessId) -> Option<&'static dyn Adapter> {
    REGISTRY.iter().copied().find(|a| a.harness() == harness)
}
