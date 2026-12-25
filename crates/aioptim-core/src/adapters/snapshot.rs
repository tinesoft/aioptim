//! Snapshot copies of SQLite stores. A harness keeps its database open in WAL mode, and opening
//! it, even read-only, can create `-wal`/`-shm` files next to it. So the core copies the database
//! with its `-wal` and `-shm` files into a temp dir under aioptim's data dir, the adapter reads the
//! copy, and the copy is deleted when the snapshot drops. A clone, where the disk makes one, takes
//! no time and no space; a full copy has a limit (ADR 0009).

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tempfile::TempDir;

/// The sidecar files SQLite keeps next to a WAL database.
const SIDECARS: [&str; 2] = ["-wal", "-shm"];

const MB: u64 = 1 << 20;
const GB: u64 = 1 << 30;
/// The largest database to copy in full.
const MAX_COPY: u64 = 2 * GB;
/// From this size on, databases are copied one at a time, and only with room to spare.
const LARGE: u64 = 64 * MB;
const SPARE: u64 = GB;
static LARGE_COPY: Mutex<()> = Mutex::new(());

/// Why there is no snapshot.
#[derive(Debug)]
pub(crate) enum NoSnapshot {
    /// It would take too long or too much space.
    Skipped(String),
    Failed(io::Error),
}

impl From<io::Error> for NoSnapshot {
    fn from(e: io::Error) -> Self {
        NoSnapshot::Failed(e)
    }
}

/// `<db><suffix>`, e.g. `opencode.db-wal`.
pub(crate) fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(db.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}

/// Deletes the copies in `parent` that a killed process left behind: they hold session text.
/// Younger ones can belong to an aioptim that is running.
pub(crate) fn sweep(parent: &Path) {
    let old = |dir: &fs::DirEntry| {
        let age = dir.metadata().ok()?.modified().ok()?.elapsed().ok()?;
        Some(age > Duration::from_secs(3600))
    };
    for dir in fs::read_dir(parent).into_iter().flatten().flatten() {
        if old(&dir) == Some(true) {
            let _ = fs::remove_dir_all(dir.path());
        }
    }
    let _ = fs::remove_dir(parent);
}

pub(crate) struct Snapshot {
    dir: TempDir,
    db: PathBuf,
}

impl Snapshot {
    /// Copies `db` and its sidecars into a new temp dir under `parent`.
    pub(crate) fn take(db: &Path, parent: &Path) -> Result<Snapshot, NoSnapshot> {
        // Another snapshot's drop removes `parent` once it is empty, so it can vanish while we
        // create it (`create_dir_all` then fails with AlreadyExists) or before we create our dir
        // in it (NotFound): retry both.
        let mut attempts = 0;
        let dir = loop {
            let made = fs::create_dir_all(parent).and_then(|()| {
                tempfile::Builder::new()
                    .prefix("snapshot-")
                    .tempdir_in(parent)
            });
            match made {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::AlreadyExists
                    ) && attempts < 16 =>
                {
                    attempts += 1
                }
                made => break made?,
            }
        };
        // From here on, its drop also cleans up after a copy that fails.
        let copy = dir.path().join(db.file_name().unwrap_or_default());
        let snapshot = Snapshot { dir, db: copy };
        copy_writable(db, snapshot.db())?;
        for suffix in SIDECARS {
            match copy_writable(&sidecar(db, suffix), &sidecar(snapshot.db(), suffix)) {
                Err(NoSnapshot::Failed(e)) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
                _ => {}
            }
        }
        Ok(snapshot)
    }

    pub(crate) fn db(&self) -> &Path {
        &self.db
    }
}

/// `fs::copy` keeps the source's permissions; a copy of a read-only store must stay writable so
/// SQLite can replay its WAL and the copy can be deleted (Windows refuses to delete read-only
/// files).
fn copy_writable(from: &Path, to: &Path) -> Result<(), NoSnapshot> {
    // Not on Windows, where the crate calls its own clone untested.
    if !(cfg!(unix) && reflink_copy::reflink(from, to).is_ok()) {
        copy_in_full(from, to)?;
    }
    let mut perms = fs::metadata(to)?.permissions();
    if perms.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(to, perms)?;
    }
    Ok(())
}

fn copy_in_full(from: &Path, to: &Path) -> Result<(), NoSnapshot> {
    let size = fs::metadata(from)?.len();
    if size > MAX_COPY {
        let (size, max) = (gb(size), MAX_COPY / GB);
        let why = format!("{size} is too large to copy (at most {max} GB)");
        return Err(NoSnapshot::Skipped(why));
    }
    // Held to the end of the copy, so the next one sees the space that is left.
    let _one = (size >= LARGE).then(|| LARGE_COPY.lock().unwrap_or_else(PoisonError::into_inner));
    if size >= LARGE {
        let free = fs4::available_space(to.parent().unwrap_or(to))?;
        if free < size + SPARE {
            let (size, spare) = (gb(size), SPARE / GB);
            let why = format!("a copy of {size} would leave less than {spare} GB of disk space");
            return Err(NoSnapshot::Skipped(why));
        }
    }
    fs::copy(from, to)?;
    Ok(())
}

fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / GB as f64)
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        let parent = self.dir.path().parent().map(Path::to_path_buf);
        let _ = fs::remove_dir_all(self.dir.path());
        // Leave no empty snapshots dir behind; another reader may still be using it, and a
        // concurrent `take` recreates it if this races its creation.
        if let Some(parent) = parent {
            let _ = fs::remove_dir(parent);
        }
    }
}
