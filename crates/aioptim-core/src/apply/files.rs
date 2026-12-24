//! Reads and replaces the files of a fix. A file is replaced in one step, so a crash leaves the
//! old one or the new one, never half of one.

use std::fs::{self, Permissions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// One file to write: what it holds now, and what it will hold. `None` is no file.
#[derive(Debug, Clone)]
pub(super) struct Planned {
    /// With links followed, so that a link stays a link.
    pub path: PathBuf,
    pub now: Option<Vec<u8>>,
    pub then: Option<Vec<u8>>,
    /// The Unix permissions for a file that is gone.
    pub mode: Option<u32>,
}

pub(super) fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The file that `path` leads to. A link to a missing file is an error.
pub(super) fn follow(path: &Path) -> io::Result<PathBuf> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => fs::canonicalize(path),
        _ => Ok(path.to_owned()),
    }
}

/// Writes every file, or none: when one fails, those already written are put back.
/// `Ok(Err(path))` names a file that isn't as planned any more.
pub(super) fn write_all(plan: &[Planned]) -> io::Result<Result<(), PathBuf>> {
    for file in plan {
        if read(&file.path)? != file.now {
            return Ok(Err(file.path.clone()));
        }
    }
    for (n, file) in plan.iter().enumerate() {
        let written = match read(&file.path) {
            Ok(now) if now != file.now => Ok(false),
            Ok(_) => put(&file.path, file.then.as_deref(), file.mode).map(|()| true),
            Err(e) => Err(e),
        };
        if let Ok(true) = written {
            continue;
        }
        for done in plan[..n].iter().rev() {
            // The first error says more than one met while putting things back.
            let _ = put(&done.path, done.now.as_deref(), done.mode);
        }
        return written.map(|_| Err(file.path.clone()));
    }
    Ok(Ok(()))
}

/// Removes the folders that hold nothing, the deepest first.
pub(super) fn remove_empty(folders: &[PathBuf]) {
    for folder in folders.iter().rev() {
        let _ = fs::remove_dir(folder);
    }
}

fn put(path: &Path, bytes: Option<&[u8]>, mode: Option<u32>) -> io::Result<()> {
    let Some(bytes) = bytes else {
        return match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    let folder = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(folder)?;
    let old = match fs::metadata(path) {
        Ok(meta) => Some(meta.permissions()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    if old.as_ref().is_some_and(Permissions::readonly) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is read-only", path.display()),
        ));
    }
    let mut builder = tempfile::Builder::new();
    builder.prefix(".aioptim-");
    // A temporary file is private by default. This is less what the user's umask takes away.
    if let (None, None, Some(ordinary)) = (&old, mode, from_mode(Some(0o666))) {
        builder.permissions(ordinary);
    }
    let mut temp = builder.tempfile_in(folder)?;
    temp.write_all(bytes)?;
    if let Some(permissions) = old.or_else(|| from_mode(mode)) {
        temp.as_file().set_permissions(permissions)?;
    }
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(unix)]
fn from_mode(mode: Option<u32>) -> Option<Permissions> {
    use std::os::unix::fs::PermissionsExt;
    mode.map(Permissions::from_mode)
}

#[cfg(not(unix))]
fn from_mode(_: Option<u32>) -> Option<Permissions> {
    None
}

#[cfg(unix)]
pub(super) fn mode(path: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(fs::metadata(path).ok()?.permissions().mode() & 0o7777)
}

#[cfg(not(unix))]
pub(super) fn mode(_: &Path) -> Option<u32> {
    None
}

/// Makes a folder only the user can open: a backup can hold what its file kept private.
pub(super) fn private_folder(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

/// Writes a file of a backup, all the way to the disk.
pub(super) fn save(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}
