//! Kilo Code (`kil`): `<XDG data>/kilo/kilo.db`, which has opencode's tables, and the task folders of
//! the extension it had before.
//!
//! See `.scratch/aioptim/research/harness-store-kilo-code.md`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::common::editor_storage;
use super::opencode::Engine;
use super::tasks::{self, Tasks};
use super::{Adapter, ReadFile, StoreFile};
use crate::model::HarnessId;
use crate::Env;

pub(crate) struct KiloCode;

static ENGINE: Engine = Engine {
    harness: HarnessId::Kil,
    folder: "kilo",
    db_var: "KILO_DB",
    // Preview releases first kept opencode's name.
    db_names: &["kilo", "opencode"],
};

static TASKS: Tasks = Tasks {
    harness: HarnessId::Kil,
    cache_in_input: true,
};

fn extensions(env: &Env) -> impl Iterator<Item = PathBuf> {
    editor_storage(env)
        .into_iter()
        .map(|storage| storage.join("kilocode.kilo-code"))
}

impl Adapter for KiloCode {
    fn harness(&self) -> HarnessId {
        HarnessId::Kil
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        let mut stores = ENGINE.stores(env);
        stores.extend(extensions(env));
        stores
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        let mut files = ENGINE.discover(env);
        files.extend(extensions(env).flat_map(|root| tasks::discover(&root)));
        files
    }

    fn read(&self, file: &StoreFile, from: &Path, only: Option<&HashSet<&str>>) -> ReadFile {
        if tasks::is_task(&file.path) {
            TASKS.read(from)
        } else {
            ENGINE.read(file, from, only)
        }
    }
}
