//! Applies fixes and undoes them. Both are shown first: a [`Preview`] or an [`UndoPreview`] holds
//! the files as they were read, and is refused once one of them has changed.
//!
//! What was applied is kept beside the database, in `backups/<fix>/` (ADR 0007).

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::findings::Finding;
use crate::fix::{Change, Fix, FixKind};
use crate::rules::RuleId;
use crate::{Env, Error, Result};

mod diff;
pub(crate) mod files;
mod rewrite;

pub use diff::{DiffLine, FileChange, FileDiff, LaterEdits};
use files::Planned;
use rewrite::{rewrite, Problem};

/// What applying a fix would write. Show it, ask, then hand it to [`Aioptim::apply`].
///
/// [`Aioptim::apply`]: crate::Aioptim::apply
#[derive(Debug, Clone, Serialize)]
pub struct Preview {
    pub title: String,
    pub files: Vec<FileDiff>,
    /// Tokens added to every session (negative when removed).
    pub always_loaded: i64,
    /// It changes the user's own setup, which every project shares.
    pub global: bool,
    #[serde(skip)]
    about: About,
    #[serde(skip)]
    plan: Vec<Planned>,
}

/// What undoing a fix would write. Show it, ask, then hand it to [`Aioptim::undo`].
///
/// [`Aioptim::undo`]: crate::Aioptim::undo
#[derive(Debug, Clone, Serialize)]
pub struct UndoPreview {
    /// The id of the applied fix.
    pub fix: String,
    pub title: String,
    /// Empty for a habit, and when the files are already back as they were.
    pub files: Vec<FileDiff>,
    pub global: bool,
    #[serde(skip)]
    plan: Vec<Planned>,
}

/// The finding that a fix was made for.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct About {
    pub finding: String,
    #[serde(deserialize_with = "rule")]
    pub rule: RuleId,
    pub project: String,
    pub global: bool,
    pub kind: FixKind,
    pub title: String,
}

fn rule<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<RuleId, D::Error> {
    let name = String::deserialize(d)?;
    RuleId::from_name(&name).ok_or_else(|| serde::de::Error::custom("unknown rule"))
}

/// A fix that was applied, as `fix.json` keeps it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Record {
    /// The finding's id, with a number after it when it isn't the first fix for it.
    #[serde(skip)]
    pub id: String,
    #[serde(flatten)]
    pub about: About,
    pub applied: DateTime<Utc>,
    pub always_loaded: i64,
    /// It changed something every project shares. `about.global` is about the finding.
    #[serde(default)]
    shared: bool,
    pub files: Vec<Saved>,
    /// Folders that were made for the files.
    folders: Vec<PathBuf>,
}

/// A changed file. `<n>.before` and `<n>.after` beside `fix.json` hold it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Saved {
    pub name: String,
    path: PathBuf,
    /// Its Unix permissions, when it existed before.
    mode: Option<u32>,
}

const RECORD: &str = "fix.json";

fn about(f: &Finding) -> About {
    About {
        finding: f.id.clone(),
        rule: f.rule,
        project: f.project.clone(),
        global: f.global,
        kind: f.fix.kind,
        title: f.title.clone(),
    }
}

pub(crate) fn preview(env: &Env, f: &Finding) -> Result<Preview> {
    if f.fix.edits.is_empty() {
        return Err(Error::Fix(match f.fix.kind {
            FixKind::Habit => "this is a habit: there is no file to change".to_owned(),
            _ => "aioptim can't make this change itself: copy the fix to a coding agent".to_owned(),
        }));
    }
    let root = Path::new(&f.project);
    let mut edits: BTreeMap<PathBuf, (String, Vec<&Change>)> = BTreeMap::new();
    for edit in &f.fix.edits {
        let path = root.join(&edit.file); // an absolute one replaces the root
        let name = env.tilde(Path::new(&edit.file)).replace('\\', "/");
        // Two names can lead to one file, such as a CLAUDE.md linked to AGENTS.md.
        let path = files::follow(&path).map_err(|e| Error::Fix(format!("{name}: {e}")))?;
        let entry = edits.entry(path).or_insert_with(|| (name, vec![]));
        entry.1.push(&edit.change);
    }
    let mut out = Preview {
        title: f.title.clone(),
        files: vec![],
        always_loaded: f.fix.always_loaded,
        global: f.global || is_global(&f.project, &f.fix),
        about: about(f),
        plan: vec![],
    };
    for (path, (name, changes)) in edits {
        let now = files::read(&path)?;
        let text = match now.as_deref().map(std::str::from_utf8) {
            Some(Ok(text)) => Some(text),
            Some(Err(_)) => return Err(Error::Fix(format!("{name} isn't a UTF-8 text file"))),
            None => None,
        };
        let toml = path.extension().is_some_and(|e| e == "toml");
        let then = rewrite(text, toml, &changes).map_err(|problem| match problem {
            Problem::Changed => Error::Changed(name.clone()),
            Problem::Unreadable(why) => Error::Fix(format!("{name}: {why}")),
        })?;
        if text == Some(then.as_str()) {
            continue;
        }
        out.add(name, path, now, Some(then.into_bytes()));
    }
    if out.plan.is_empty() {
        return Err(Error::Fix("the files already say this".to_owned()));
    }
    Ok(out)
}

/// Whether a fix changes a file that isn't the project's own: it, or a folder it is in, can be a
/// link to the user's own setup. Without edits, the file it names counts.
pub(crate) fn is_global(project: &str, fix: &Fix) -> bool {
    if project.is_empty() {
        return true;
    }
    let real = |path: &Path| {
        // A new file is in the first folder above it that is there.
        let there = path.ancestors().find_map(|p| fs::canonicalize(p).ok());
        there.unwrap_or_else(|| path.to_owned())
    };
    let root = real(Path::new(project));
    let outside = |file: &str| !real(&Path::new(project).join(file)).starts_with(&root);
    if fix.edits.is_empty() {
        let target = fix.target.as_deref().filter(|t| !t.starts_with('~'));
        return target.is_some_and(outside);
    }
    let mut edits = fix.edits.iter();
    edits.any(|e| !of_project(&e.change) && outside(&e.file))
}

/// Whether a change to a file outside the project is about that project only: Claude Code keeps
/// some of a project's settings in the user's own file.
fn of_project(change: &Change) -> bool {
    matches!(change, Change::RemoveKey { path } if path.first().is_some_and(|k| k == "projects"))
}

impl Preview {
    fn add(&mut self, name: String, path: PathBuf, now: Option<Vec<u8>>, then: Option<Vec<u8>>) {
        self.files
            .push(file_diff(name, &path, now.as_deref(), then.as_deref()));
        self.plan.push(Planned {
            mode: files::mode(&path),
            path,
            now,
            then,
        });
    }
}

fn file_diff(name: String, path: &Path, now: Option<&[u8]>, then: Option<&[u8]>) -> FileDiff {
    FileDiff {
        name,
        path: path.to_owned(),
        change: diff::change(now, then),
        lines: diff::lines(now, then),
        later_edits: LaterEdits::None,
    }
}

/// The applied fixes of this machine, on disk.
pub(crate) struct Backups {
    dir: PathBuf,
}

impl Backups {
    pub fn new(env: &Env) -> Backups {
        Backups {
            dir: env.data_dir().join("backups"),
        }
    }

    /// Every applied fix, the oldest first. One that can't be read is left out.
    pub fn records(&self) -> Result<Vec<Record>> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e.into()),
        };
        let mut out: Vec<Record> = entries
            .flatten()
            .filter_map(|e| self.record(&e.file_name().to_string_lossy()))
            .collect();
        out.sort_by(|a, b| (a.applied, &a.id).cmp(&(b.applied, &b.id)));
        Ok(out)
    }

    fn record(&self, id: &str) -> Option<Record> {
        let text = fs::read_to_string(self.dir.join(id).join(RECORD)).ok()?;
        let record: Record = serde_json::from_str(&text).ok()?;
        Some(Record {
            id: id.to_owned(),
            ..record
        })
    }

    /// Saves the backup, then writes the files. The record comes first: without it, a crash in
    /// between would leave a change that can't be undone.
    pub fn apply(&self, preview: &Preview, now: DateTime<Utc>) -> Result<Record> {
        let mut record = Record {
            id: String::new(),
            about: preview.about.clone(),
            applied: now,
            always_loaded: preview.always_loaded,
            shared: preview.global,
            files: vec![],
            folders: vec![],
        };
        for (shown, planned) in preview.files.iter().zip(&preview.plan) {
            record.files.push(Saved {
                name: shown.name.clone(),
                path: planned.path.clone(),
                mode: planned.mode,
            });
            // Known before they are made, for the same reason.
            let folder = planned.path.parent().unwrap_or(Path::new(""));
            let missing: Vec<_> = folder.ancestors().take_while(|f| !f.exists()).collect();
            for folder in missing.into_iter().rev() {
                if !record.folders.iter().any(|f| f == folder) {
                    record.folders.push(folder.to_owned());
                }
            }
        }
        let folder = self.save(&mut record, &preview.plan)?;
        let failed = match files::write_all(&preview.plan) {
            Ok(Ok(())) => return Ok(record),
            Ok(Err(path)) => Error::Changed(name_of(&path, &record.files)),
            Err(e) => e.into(),
        };
        files::remove_empty(&record.folders);
        fs::remove_dir_all(folder)?;
        Err(failed)
    }

    /// Records a habit the user took up.
    pub fn habit(&self, f: &Finding, now: DateTime<Utc>) -> Result<Record> {
        let mut record = Record {
            id: String::new(),
            about: about(f),
            applied: now,
            always_loaded: 0,
            shared: f.global,
            files: vec![],
            folders: vec![],
        };
        self.save(&mut record, &[])?;
        Ok(record)
    }

    fn save(&self, record: &mut Record, plan: &[Planned]) -> Result<PathBuf> {
        if !self.dir.exists() {
            files::private_folder(&self.dir)?;
        }
        let mut n = 1;
        let folder = loop {
            record.id = match n {
                1 => record.about.finding.clone(),
                n => format!("{}-{n}", record.about.finding),
            };
            let folder = self.dir.join(&record.id);
            match files::private_folder(&folder) {
                Ok(()) => break folder,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(e.into()),
            }
        };
        let write = || -> Result<()> {
            for (n, file) in plan.iter().enumerate() {
                for (side, bytes) in [("before", &file.now), ("after", &file.then)] {
                    if let Some(bytes) = bytes {
                        files::save(&folder.join(format!("{n}.{side}")), bytes)?;
                    }
                }
            }
            let text = serde_json::to_vec_pretty(&*record).map_err(io::Error::from)?;
            files::save(&folder.join(RECORD), &text)?;
            Ok(())
        };
        if let Err(e) = write() {
            let _ = fs::remove_dir_all(&folder);
            return Err(e);
        }
        Ok(folder)
    }

    pub fn preview_undo(&self, id: &str) -> Result<UndoPreview> {
        // An id from the command line must not lead out of the folder.
        let plain = id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        let record = Some(id)
            .filter(|id| plain && !id.is_empty())
            .and_then(|id| self.record(id))
            .ok_or_else(|| Error::Fix(format!("no applied fix is called {id}")))?;
        let folder = self.dir.join(id);
        let mut out = UndoPreview {
            fix: record.id,
            title: record.about.title,
            files: vec![],
            global: record.shared || record.about.global,
            plan: vec![],
        };
        for (n, file) in record.files.into_iter().enumerate() {
            let before = files::read(&folder.join(format!("{n}.before")))?;
            let after = files::read(&folder.join(format!("{n}.after")))?;
            let now = files::read(&file.path)?;
            if now == before {
                continue; // already back
            }
            let (then, later_edits) = restored(before, after.as_deref(), now.as_deref());
            if now == then {
                continue; // the fix was taken out by hand
            }
            out.files.push(FileDiff {
                later_edits,
                ..file_diff(file.name, &file.path, now.as_deref(), then.as_deref())
            });
            out.plan.push(Planned {
                path: file.path,
                now,
                then,
                mode: file.mode,
            });
        }
        Ok(out)
    }

    pub fn undo(&self, preview: &UndoPreview) -> Result<()> {
        let record = self
            .record(&preview.fix)
            .ok_or_else(|| Error::Fix(format!("{} is already undone", preview.fix)))?;
        if let Err(path) = files::write_all(&preview.plan)? {
            return Err(Error::Changed(name_of(&path, &record.files)));
        }
        files::remove_empty(&record.folders);
        fs::remove_dir_all(self.dir.join(&preview.fix))?;
        Ok(())
    }
}

fn name_of(path: &Path, files: &[Saved]) -> String {
    let file = files.iter().find(|f| f.path == path);
    file.map_or_else(|| path.display().to_string(), |f| f.name.clone())
}

/// What a file holds once the fix is undone, and what becomes of the edits made since.
fn restored(
    before: Option<Vec<u8>>,
    after: Option<&[u8]>,
    now: Option<&[u8]>,
) -> (Option<Vec<u8>>, LaterEdits) {
    let Some(edited) = now.filter(|now| Some(*now) != after) else {
        return (before, LaterEdits::None);
    };
    let text = |bytes| std::str::from_utf8(bytes).ok();
    let sides = (
        text(after.unwrap_or_default()),
        text(edited),
        text(before.as_deref().unwrap_or_default()),
    );
    let (Some(after), Some(now), Some(old)) = sides else {
        return (before, LaterEdits::Lost);
    };
    match diffy::merge(after, now, old) {
        Ok(merged) if merged.trim().is_empty() && before.is_none() => (None, LaterEdits::Kept),
        Ok(merged) => (Some(merged.into_bytes()), LaterEdits::Kept),
        Err(_) => (before, LaterEdits::Lost),
    }
}
