//! The facade the front ends use: scan the stores, then ask for findings or sources.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rayon::prelude::*;
use serde::Serialize;

use crate::adapters::{self, Adapter, AdapterWarning, ReadFile, StoreFile};
use crate::apply::{self, Backups, Preview, UndoPreview};
use crate::config::Config;
use crate::db::{Db, Stamp};
use crate::findings::{
    self, AppliedFix, Filter, Finding, ProjectReport, Report, Retro, RetroEstimate, RetroRequest,
    SessionReport, Spend,
};
use crate::fix::FixKind;
use crate::model::{Event, HarnessId, Session, Tier};
use crate::prices::Prices;
use crate::rules::Found;
use crate::{Env, Error, Result};

/// Store files read so far, and in all.
#[derive(Debug, Clone, Copy)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScanSummary {
    /// Store files found.
    pub files: usize,
    /// Those that were new or changed.
    pub read: usize,
}

/// One harness, as `aioptim sources` lists it.
#[derive(Debug, Clone, Serialize)]
pub struct SourceReport {
    pub harness: HarnessId,
    pub name: &'static str,
    pub tier: Tier,
    /// Whether this version can read it.
    pub supported: bool,
    /// Where its sessions are, for the stores that exist.
    pub stores: Vec<PathBuf>,
    /// Sessions measured so far, including those the harness has deleted since.
    pub sessions: u64,
    pub problems: Vec<String>,
}

pub struct Aioptim {
    pub(crate) env: Env,
    pub(crate) db: Db,
    pub(crate) config: Config,
    pub(crate) prices: Prices,
}

/// Store files parsed at once: enough to keep every core busy, few enough to fit in memory.
const BATCH: usize = 64;
/// A longer gap between two events is time nobody was working.
const MAX_STEP_MS: i64 = 30 * 60_000;

impl Aioptim {
    pub fn open(env: Env) -> Result<Aioptim> {
        let config = Config::read(&env);
        let mut prices = Prices::read(&env);
        prices.override_with(&config.prices);
        Ok(Aioptim {
            db: Db::open(&env.data_dir())?,
            config,
            prices,
            env,
        })
    }

    pub fn env(&self) -> &Env {
        &self.env
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn prices(&self) -> &Prices {
        &self.prices
    }

    /// Whether no session was ever measured.
    pub fn is_new(&self) -> Result<bool> {
        self.db.is_empty()
    }

    /// Reads the store files that are new or changed since the last scan.
    pub fn scan(&mut self, on_progress: &mut dyn FnMut(Progress)) -> Result<ScanSummary> {
        let temp = self.db.snapshots();
        adapters::sweep(&temp);
        let known = self.db.stamps()?;
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let mut find = |adapter: &'static dyn Adapter, files: Vec<StoreFile>| {
            let new = files.into_iter().filter(|f| seen.insert(f.path.clone()));
            new.filter_map(|file| {
                let stamp = Stamp::of(&file)?;
                (known.get(&file.path) != Some(&stamp)).then_some((adapter, file, stamp))
            })
            .collect::<Vec<_>>()
        };
        let mut changed = vec![];
        for adapter in adapters::registry() {
            changed.extend(find(*adapter, adapter.discover(&self.env)));
        }
        let mut read = self.read_files(changed, 0, &temp, on_progress)?;
        // Those sessions say where the projects are, which can hold sessions too.
        let projects = self.db.projects()?;
        let mut changed = vec![];
        for adapter in adapters::registry() {
            changed.extend(find(*adapter, adapter.in_projects(&self.env, &projects)));
        }
        if !changed.is_empty() {
            read += self.read_files(changed, read, &temp, on_progress)?;
        }
        Ok(ScanSummary {
            files: seen.len(),
            read,
        })
    }

    /// Reads these store files and measures their sessions, after the `before` files that this scan
    /// has read already. Returns how many it read.
    fn read_files(
        &mut self,
        mut changed: Vec<(&'static dyn Adapter, StoreFile, Stamp)>,
        before: usize,
        temp: &Path,
        on_progress: &mut dyn FnMut(Progress),
    ) -> Result<usize> {
        // Oldest first, so a copied session is measured after the one it was copied from.
        changed.sort_by(|a, b| (a.2.mtime, &a.1.path).cmp(&(b.2.mtime, &b.1.path)));
        let total = before + changed.len();
        let mut done = before;
        on_progress(Progress { done, total });
        for batch in changed.chunks(BATCH) {
            let read: Vec<ReadFile> = batch
                .par_iter()
                .map(|(adapter, file, _)| file.open(temp).read(*adapter, None))
                .collect();
            self.db.transaction(|w| {
                for ((adapter, file, stamp), read) in batch.iter().zip(read) {
                    let problem = read.warnings.first().map(problem);
                    let id = w.file(
                        adapter.harness(),
                        file,
                        *stamp,
                        problem.as_deref(),
                        &read.sessions,
                    )?;
                    for mut session in read.sessions {
                        // A retro is aioptim's own session, not the user's.
                        if session
                            .project
                            .as_deref()
                            .is_some_and(findings::is_retro_folder)
                        {
                            continue;
                        }
                        w.drop_copied(&mut session)?;
                        if !session.has_calls() {
                            continue;
                        }
                        let found = Found::read(&session);
                        let project = project_name(&session);
                        w.session(id, &session, &project, active_ms(&session), &found)?;
                    }
                }
                Ok(())
            })?;
            done += batch.len();
            on_progress(Progress { done, total });
        }
        Ok(changed.len())
    }

    /// What to change, by project, most valuable first.
    pub fn findings(&self, filter: &Filter) -> Result<Report> {
        findings::report(self, filter)
    }

    /// Where the tokens went, by day, project and harness.
    pub fn spend(&self, filter: &Filter) -> Result<Spend> {
        findings::spend(self, filter)
    }

    /// The sessions with the most avoidable work, at most `limit`. `report` says what is
    /// avoidable: it must come from the same filter.
    pub fn sessions(
        &self,
        filter: &Filter,
        report: &Report,
        limit: usize,
    ) -> Result<Vec<SessionReport>> {
        findings::sessions(self, filter, report, limit)
    }

    /// What the fix of a finding would write, to show before asking. Nothing is written.
    ///
    /// `Error::Changed` when a file isn't as it was when the finding was made: ask for the
    /// findings again. `Error::Fix` when there is nothing aioptim can write: a habit (see
    /// [`mark_done`]), a brief, a fix that is applied already.
    ///
    /// [`mark_done`]: Aioptim::mark_done
    pub fn preview(&self, finding: &Finding) -> Result<Preview> {
        self.not_applied(finding)?;
        apply::preview(&self.env, finding)
    }

    /// Writes what the user confirmed. When a file has changed since the preview, nothing is
    /// written and the error is `Error::Changed`: make a new preview and ask again.
    pub fn apply(&self, preview: &Preview, now: DateTime<Utc>) -> Result<AppliedFix> {
        let record = Backups::new(&self.env).apply(preview, now)?;
        self.applied_fix(&record.id)
    }

    /// Records that the user took up a habit, to measure it like a fix. Undoing it forgets it.
    pub fn mark_done(&self, finding: &Finding, now: DateTime<Utc>) -> Result<AppliedFix> {
        if finding.fix.kind != FixKind::Habit {
            return Err(Error::Fix("only a habit can be marked as done".to_owned()));
        }
        self.not_applied(finding)?;
        let record = Backups::new(&self.env).habit(finding, now)?;
        self.applied_fix(&record.id)
    }

    /// What undoing an applied fix would write, to show before asking. Edits made to a file since
    /// the fix are kept where they can be: see [`FileDiff::later_edits`].
    ///
    /// [`FileDiff::later_edits`]: crate::FileDiff::later_edits
    pub fn preview_undo(&self, fix: &str) -> Result<UndoPreview> {
        Backups::new(&self.env).preview_undo(fix)
    }

    /// Takes back what the user confirmed, and forgets the fix. `Error::Changed` as for `apply`.
    pub fn undo(&self, preview: &UndoPreview) -> Result<()> {
        Backups::new(&self.env).undo(preview)
    }

    /// Every fix that was applied and not undone, with its result, the newest first.
    pub fn applied(&self) -> Result<Vec<AppliedFix>> {
        findings::applied(self)
    }

    /// What a retro of a project would send, to show before asking. `project` is one of the
    /// projects that `findings` gave for `filter`. Nothing is sent: the front end hands
    /// [`RetroRequest::instructions`] and [`RetroRequest::data`] to a harness, and its answer to
    /// [`finish_retro`].
    ///
    /// [`finish_retro`]: Aioptim::finish_retro
    pub fn prepare_retro(&self, project: &ProjectReport, filter: &Filter) -> Result<RetroRequest> {
        findings::prepare_retro(self, project, filter)
    }

    /// About what a retro costs with `harness`, for the model its last session used.
    pub fn estimate_retro(
        &self,
        request: &RetroRequest,
        harness: HarnessId,
    ) -> Result<RetroEstimate> {
        findings::estimate_retro(self, request, harness)
    }

    /// Checks what the model answered and keeps what holds up, in place of the project's last
    /// retro. `findings` then has the new findings and the verdicts. `Error::Retro` when the
    /// answer isn't in the format asked for: the last retro stays.
    pub fn finish_retro(
        &self,
        request: &RetroRequest,
        harness: HarnessId,
        answer: &str,
        now: DateTime<Utc>,
    ) -> Result<Retro> {
        findings::finish_retro(&self.env, request, harness, answer, now)
    }

    /// The last retro of a project, by its path.
    pub fn last_retro(&self, project: &str) -> Result<Option<Retro>> {
        findings::last_retro(&self.env, project)
    }

    fn applied_fix(&self, id: &str) -> Result<AppliedFix> {
        let found = self.applied()?.into_iter().find(|f| f.id == id);
        found.ok_or_else(|| Error::Fix(format!("the record of {id} can't be read")))
    }

    /// An error while the last fix of this finding works, or may still turn out to.
    fn not_applied(&self, finding: &Finding) -> Result<()> {
        let applied = self.applied()?;
        match applied.iter().find(|a| a.finding == finding.id) {
            Some(a) if !a.failed() => Err(Error::Fix(format!("already applied, as {}", a.id))),
            _ => Ok(()),
        }
    }

    /// Every harness, and what is known of it.
    pub fn sources(&self) -> Result<Vec<SourceReport>> {
        let projects = self.db.projects()?;
        HarnessId::all()
            .iter()
            .map(|h| {
                let adapter = adapters::adapter(h.id);
                let stores = adapter.map(|a| {
                    let own = a.in_projects(&self.env, &projects).into_iter();
                    let mut stores = a.stores(&self.env);
                    stores.extend(own.map(|f| f.path));
                    let mut seen = HashSet::new();
                    stores.retain(|p| p.exists() && seen.insert(p.clone()));
                    stores
                });
                let (sessions, problems) = self.db.counts(h.id)?;
                Ok(SourceReport {
                    harness: h.id,
                    name: h.name,
                    tier: h.tier,
                    supported: adapter.is_some(),
                    stores: stores.unwrap_or_default(),
                    sessions,
                    problems,
                })
            })
            .collect()
    }
}

fn problem(warning: &AdapterWarning) -> String {
    match warning {
        AdapterWarning::ParseErrors { count, first } => {
            let s = if *count == 1 { "" } else { "s" };
            format!("{count} unreadable record{s} ({first})")
        }
        AdapterWarning::StoreUnreadable { why, .. } => format!("not readable: {why}"),
        AdapterWarning::StoreSkipped { why } => format!("skipped: {why}"),
        AdapterWarning::UnknownFormat { what } => format!("unknown format: {what}"),
    }
}

/// The project a session belongs to; empty when none is recorded. A worktree that Claude Code
/// made belongs to the repo it was made from.
fn project_name(session: &Session) -> String {
    let Some(project) = session.project.as_deref() else {
        return String::new();
    };
    one_spelling(&repo_of_worktree(project).display().to_string())
}

/// A Windows path the way Windows shows it, `C:\code\shop`: an editor writes `c:/code/shop`, and
/// it is the same project.
fn one_spelling(path: &str) -> String {
    let bytes = path.as_bytes();
    let drive = bytes.first().is_some_and(u8::is_ascii_alphabetic) && bytes.get(1) == Some(&b':');
    if !(drive && matches!(bytes.get(2), Some(b'/' | b'\\'))) {
        return path.to_owned();
    }
    path[..1].to_ascii_uppercase() + &path[1..].replace('/', "\\")
}

fn repo_of_worktree(path: &Path) -> &Path {
    path.ancestors()
        .find(|a| a.ends_with(".claude/worktrees"))
        .and_then(|a| a.parent()?.parent())
        .unwrap_or(path)
}

/// The time the model and its tools worked. The wait for the user's next message doesn't count.
fn active_ms(session: &Session) -> u64 {
    let mut total = 0;
    let mut last: Option<DateTime<Utc>> = None;
    for event in &session.events {
        let Some(ts) = event.ts() else { continue };
        if let (Some(before), false) = (last, matches!(event, Event::Prompt { .. })) {
            let step = (ts - before).num_milliseconds();
            if (0..=MAX_STEP_MS).contains(&step) {
                total += step as u64;
            }
        }
        // Tools can run side by side and end out of order.
        last = last.max(Some(ts));
    }
    total
}
