//! The local database: numbers about each session, kept after the harness deletes the session
//! (ADR 0002). It holds no session text, command or prompt: a hit's subject is only a hash.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDate, Utc};
use rusqlite::{params, Connection, OptionalExtension};

use crate::adapters::StoreFile;
use crate::facts::Fact;
use crate::model::{Event, HarnessId, Session, Usage};
use crate::rules::{Found, Hit, RuleId, Waste};
use crate::Result;

/// Bump when an adapter or a rule reads a session differently: every store file is read again.
const READER_VERSION: i64 = 12;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS files (
    id INTEGER PRIMARY KEY, harness TEXT NOT NULL, path TEXT NOT NULL UNIQUE,
    mtime INTEGER NOT NULL, size INTEGER NOT NULL, version INTEGER NOT NULL, problem TEXT);
CREATE TABLE IF NOT EXISTS sessions (
    id INTEGER PRIMARY KEY, file INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    harness TEXT NOT NULL, session TEXT NOT NULL, root TEXT NOT NULL, project TEXT NOT NULL,
    started INTEGER NOT NULL, updated INTEGER NOT NULL, active_ms INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS sessions_file ON sessions(file);
CREATE INDEX IF NOT EXISTS sessions_session ON sessions(session);
CREATE INDEX IF NOT EXISTS sessions_updated ON sessions(updated);
CREATE TABLE IF NOT EXISTS usage (
    session INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, model TEXT NOT NULL,
    calls INTEGER NOT NULL, input INTEGER NOT NULL, output INTEGER NOT NULL,
    cache_read INTEGER NOT NULL, cache_write INTEGER NOT NULL, cache_write_1h INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS usage_session ON usage(session);
CREATE TABLE IF NOT EXISTS daily (
    session INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, day INTEGER NOT NULL,
    model TEXT NOT NULL, input INTEGER NOT NULL, output INTEGER NOT NULL,
    cache_read INTEGER NOT NULL, cache_write INTEGER NOT NULL, cache_write_1h INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS daily_session ON daily(session);
CREATE TABLE IF NOT EXISTS hits (
    session INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, rule TEXT NOT NULL,
    subject INTEGER NOT NULL, count INTEGER NOT NULL, entered INTEGER NOT NULL,
    carried INTEGER NOT NULL, rewritten INTEGER NOT NULL, ms INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS hits_session ON hits(session);
CREATE TABLE IF NOT EXISTS overlaps (
    session INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, first INTEGER NOT NULL,
    second INTEGER NOT NULL, third INTEGER, carried INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS overlaps_session ON overlaps(session);
CREATE TABLE IF NOT EXISTS summed (
    session INTEGER PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE, calls INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS calls (
    id INTEGER PRIMARY KEY, session INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE);
CREATE INDEX IF NOT EXISTS calls_session ON calls(session);
CREATE TABLE IF NOT EXISTS facts (
    session INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, fact INTEGER NOT NULL,
    PRIMARY KEY (session, fact)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS facts_fact ON facts(fact);
CREATE TABLE IF NOT EXISTS reads (
    session INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, file INTEGER NOT NULL,
    tokens INTEGER NOT NULL, PRIMARY KEY (session, file)) WITHOUT ROWID;
";

pub(crate) struct Db {
    conn: Connection,
    dir: PathBuf,
}

/// Size and time of a store file: when both are unchanged, it isn't read again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub mtime: i64,
    pub size: i64,
}

impl Stamp {
    /// The latest time and the total size of the file's parts; `None` when it is gone.
    pub fn of(file: &StoreFile) -> Option<Stamp> {
        let mut parts = file.parts().into_iter().map(|p| Stamp::of_part(&p));
        let main = parts.next()??;
        Some(parts.flatten().fold(main, |sum, part| Stamp {
            mtime: sum.mtime.max(part.mtime),
            size: sum.size + part.size,
        }))
    }

    fn of_part(path: &Path) -> Option<Stamp> {
        let meta = fs::metadata(path).ok()?;
        let mtime = meta
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        Some(Stamp {
            mtime: mtime.as_nanos() as i64,
            size: meta.len() as i64,
        })
    }
}

/// One session's numbers.
#[derive(Debug, Clone)]
pub(crate) struct SessionRow {
    pub id: i64,
    pub harness: HarnessId,
    pub session: String,
    /// The session the user started: itself, or a subagent's parent.
    pub root: String,
    pub project: String,
    pub path: PathBuf,
    pub started: DateTime<Utc>,
    pub updated: DateTime<Utc>,
    pub active_ms: u64,
    /// By model: how many calls, and their tokens. No calls for a sum that doesn't say.
    pub usage: Vec<(String, u64, Usage)>,
    /// For a session that only records a sum of its tokens, the calls it shows. It may have made
    /// more.
    pub summed: Option<u64>,
    pub hits: Vec<HitRow>,
    /// The subjects of 2 or 3 of the hits, and the `Waste::carried` that each of them counts.
    pub overlaps: Vec<([Option<i64>; 3], u64)>,
}

/// The tokens of one local day and model.
pub(crate) type DayUsage = (NaiveDate, String, Usage);

#[derive(Debug, Clone, Copy)]
pub(crate) struct HitRow {
    pub rule: RuleId,
    pub subject: i64,
    /// How often it happened in the session.
    pub count: u64,
    pub waste: Waste,
    pub ms: u64,
}

impl SessionRow {
    /// How many calls sent what every call loads, as far as the session says; `None` when it
    /// records no tokens.
    pub fn calls(&self) -> Option<u64> {
        let calls = self.usage.iter().map(|(_, n, _)| n).sum();
        Some(self.summed.unwrap_or(calls)).filter(|n| *n > 0)
    }
}

pub(crate) fn hash(parts: &[&str]) -> i64 {
    let mut h = blake3::Hasher::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update(&[0]);
    }
    let mut first = [0; 8];
    first.copy_from_slice(&h.finalize().as_bytes()[..8]);
    i64::from_le_bytes(first)
}

/// Identifies a finding: the same rule on the same subject in the same project. For a rule that
/// spans projects, the project doesn't count.
pub(crate) fn finding_hash(project: &str, rule: RuleId, subject: &str) -> i64 {
    let project = if rule.spans_projects() { "" } else { project };
    hash(&[project, rule.name(), subject])
}

impl Db {
    pub fn open(dir: &Path) -> Result<Db> {
        fs::create_dir_all(dir)?;
        let conn = Connection::open(dir.join("aioptim.db"))?;
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.execute_batch(SCHEMA)?;
        Ok(Db {
            conn,
            dir: dir.to_owned(),
        })
    }

    /// Where snapshot copies of SQLite stores are made.
    pub fn snapshots(&self) -> PathBuf {
        self.dir.join("snapshots")
    }

    pub fn is_empty(&self) -> Result<bool> {
        let sql = "SELECT NOT EXISTS (SELECT 1 FROM sessions)";
        Ok(self.conn.query_row(sql, [], |r| r.get(0))?)
    }

    /// The projects any session was in.
    pub fn projects(&self) -> Result<Vec<PathBuf>> {
        let mut s = self.conn.prepare(
            "SELECT DISTINCT project FROM sessions WHERE project != '' ORDER BY project",
        )?;
        let rows = s.query_map([], |r| Ok(PathBuf::from(r.get::<_, String>(0)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The stamps of the store files already read by this version.
    pub fn stamps(&self) -> Result<HashMap<PathBuf, Stamp>> {
        let mut s = self
            .conn
            .prepare("SELECT path, mtime, size FROM files WHERE version = ?1")?;
        let rows = s.query_map([READER_VERSION], |r| {
            Ok((
                PathBuf::from(r.get::<_, String>(0)?),
                Stamp {
                    mtime: r.get(1)?,
                    size: r.get(2)?,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn transaction<T>(&mut self, work: impl FnOnce(&Writer) -> Result<T>) -> Result<T> {
        let tx = self.conn.transaction()?;
        let out = work(&Writer { conn: &tx })?;
        tx.commit()?;
        Ok(out)
    }

    /// Drops the start of a session that was copied from another one, as a fork or a resumed
    /// session is, so its tokens count once.
    pub fn drop_copied(&self, session: &mut Session, own: Option<i64>) -> Result<()> {
        drop_copied(&self.conn, session, own)
    }

    pub fn sessions(&self, since: Option<DateTime<Utc>>) -> Result<Vec<SessionRow>> {
        let since = since.map_or(i64::MIN, |t| t.timestamp_millis());
        let mut s = self.conn.prepare(
            "SELECT s.id, s.harness, s.session, s.root, s.project, f.path, s.updated, s.active_ms,
                s.started
             FROM sessions s JOIN files f ON f.id = s.file
             WHERE s.updated >= ?1 ORDER BY s.updated DESC, s.id",
        )?;
        let mut out: Vec<SessionRow> = vec![];
        let mut rows = s.query([since])?;
        while let Some(r) = rows.next()? {
            let Some(harness) = HarnessId::from_code(&r.get::<_, String>(1)?) else {
                continue;
            };
            out.push(SessionRow {
                id: r.get(0)?,
                harness,
                session: r.get(2)?,
                root: r.get(3)?,
                project: r.get(4)?,
                path: PathBuf::from(r.get::<_, String>(5)?),
                updated: DateTime::from_timestamp_millis(r.get(6)?).unwrap_or_default(),
                active_ms: r.get(7)?,
                started: DateTime::from_timestamp_millis(r.get(8)?).unwrap_or_default(),
                usage: vec![],
                summed: None,
                hits: vec![],
                overlaps: vec![],
            });
        }
        let at: HashMap<i64, usize> = out.iter().enumerate().map(|(i, s)| (s.id, i)).collect();
        let mut s = self.conn.prepare(
            "SELECT session, model, calls, input, output, cache_read, cache_write, cache_write_1h
             FROM usage",
        )?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            if let Some(&i) = at.get(&r.get::<_, i64>(0)?) {
                out[i].usage.push((
                    r.get(1)?,
                    r.get(2)?,
                    Usage {
                        input: r.get(3)?,
                        output: r.get(4)?,
                        cache_read: r.get(5)?,
                        cache_write: r.get(6)?,
                        cache_write_1h: r.get(7)?,
                    },
                ));
            }
        }
        let mut s = self.conn.prepare("SELECT session, calls FROM summed")?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            if let Some(&i) = at.get(&r.get::<_, i64>(0)?) {
                out[i].summed = Some(r.get(1)?);
            }
        }
        let mut s = self.conn.prepare(
            "SELECT session, rule, subject, entered, carried, rewritten, ms, count FROM hits",
        )?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            let rule = RuleId::from_name(&r.get::<_, String>(1)?);
            if let (Some(&i), Some(rule)) = (at.get(&r.get::<_, i64>(0)?), rule) {
                out[i].hits.push(HitRow {
                    rule,
                    subject: r.get(2)?,
                    waste: Waste {
                        entered: r.get(3)?,
                        carried: r.get(4)?,
                        rewritten: r.get(5)?,
                    },
                    ms: r.get(6)?,
                    count: r.get(7)?,
                });
            }
        }
        let mut s = self
            .conn
            .prepare("SELECT session, first, second, third, carried FROM overlaps")?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            if let Some(&i) = at.get(&r.get::<_, i64>(0)?) {
                let hits = [r.get(1)?, r.get(2)?, r.get(3)?];
                out[i].overlaps.push((hits, r.get(4)?));
            }
        }
        Ok(out)
    }

    /// The tokens of each session by local day and model, by row id. Sessions measured before
    /// this was kept have none.
    pub fn daily(&self) -> Result<HashMap<i64, Vec<DayUsage>>> {
        let mut s = self.conn.prepare(
            "SELECT session, day, model, input, output, cache_read, cache_write, cache_write_1h
             FROM daily",
        )?;
        let mut out: HashMap<i64, Vec<DayUsage>> = HashMap::new();
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            let Some(day) = NaiveDate::from_epoch_days(r.get(1)?) else {
                continue;
            };
            let usage = Usage {
                input: r.get(3)?,
                output: r.get(4)?,
                cache_read: r.get(5)?,
                cache_write: r.get(6)?,
                cache_write_1h: r.get(7)?,
            };
            let days = out.entry(r.get(0)?).or_default();
            days.push((day, r.get(2)?, usage));
        }
        Ok(out)
    }

    /// The sessions that hold a fact, by row id.
    pub fn holders(&self, fact: Fact) -> Result<HashSet<i64>> {
        let mut s = self
            .conn
            .prepare_cached("SELECT session FROM facts WHERE fact = ?1")?;
        let rows = s.query_map([fact.hash()], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// For each subagent session, the files it read whole that its parent read whole too: how
    /// many, and their tokens.
    pub fn repeated_reads(&self) -> Result<HashMap<i64, (u64, u64)>> {
        // `CROSS JOIN` keeps this order: starting from the reads would compare each with all.
        let mut s = self.conn.prepare(
            "SELECT s.id, count(*), sum(r.tokens) FROM sessions s
             CROSS JOIN sessions p ON p.session = s.root AND p.harness = s.harness
             CROSS JOIN reads r ON r.session = s.id
             CROSS JOIN reads q ON q.session = p.id AND q.file = r.file
             WHERE s.session != s.root GROUP BY s.id",
        )?;
        let rows = s.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Sessions the user started, and store files with a problem, for one harness.
    pub fn counts(&self, harness: HarnessId) -> Result<(u64, Vec<String>)> {
        let sessions = self.conn.query_row(
            "SELECT count(DISTINCT root) FROM sessions WHERE harness = ?1",
            [harness.code()],
            |r| r.get(0),
        )?;
        let mut s = self.conn.prepare(
            "SELECT problem FROM files WHERE harness = ?1 AND problem IS NOT NULL ORDER BY path",
        )?;
        let problems = s
            .query_map([harness.code()], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok((sessions, problems))
    }
}

/// Writes inside one transaction.
pub(crate) struct Writer<'a> {
    conn: &'a Connection,
}

impl Writer<'_> {
    /// Records a store file as read, and returns its id. What was known of the `read` sessions that
    /// can be measured is dropped, and so is any other session of the file. Those others stay when
    /// the harness deleted them from a database, or when the file, or a part of it, can't be read
    /// any more: numbers outlive the sessions (ADR 0002).
    pub fn file(
        &self,
        harness: HarnessId,
        file: &StoreFile,
        stamp: Stamp,
        problem: Option<&str>,
        read: &[Session],
    ) -> Result<i64> {
        let path = file.path.to_string_lossy();
        let id = self.conn.query_row(
            "INSERT INTO files (harness, path, mtime, size, version, problem)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (path) DO UPDATE SET harness = excluded.harness, mtime = excluded.mtime,
                size = excluded.size, version = excluded.version, problem = excluded.problem
             RETURNING id",
            params![
                harness.code(),
                path,
                stamp.mtime,
                stamp.size,
                READER_VERSION,
                problem
            ],
            |r| r.get(0),
        )?;
        let mut read = read.iter().filter(|s| s.has_calls()).peekable();
        if file.sqlite || problem.is_some() || read.peek().is_none() {
            let mut old = self
                .conn
                .prepare_cached("DELETE FROM sessions WHERE file = ?1 AND session = ?2")?;
            for session in read {
                old.execute(params![id, session.key.id])?;
            }
        } else {
            self.conn
                .execute("DELETE FROM sessions WHERE file = ?1", [id])?;
        }
        Ok(id)
    }

    pub fn drop_copied(&self, session: &mut Session) -> Result<()> {
        drop_copied(self.conn, session, None)
    }

    pub fn session(
        &self,
        file: i64,
        session: &Session,
        project: &str,
        active_ms: u64,
        found: &Found,
    ) -> Result<()> {
        let root = session.parent.as_ref().unwrap_or(&session.key);
        self.conn.execute(
            "INSERT INTO sessions (file, harness, session, root, project, started, updated, active_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                file,
                session.key.harness.code(),
                session.key.id,
                root.id,
                project,
                session.started.timestamp_millis(),
                session.updated.timestamp_millis(),
                active_ms
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        let mut usage: Vec<(&str, u64, Usage)> = vec![];
        let mut daily: BTreeMap<(i32, &str), Usage> = BTreeMap::new();
        for event in &session.events {
            let (model, calls, u, ts) = match event {
                Event::Call(call) => {
                    if let Some(call_id) = &call.id {
                        self.conn.execute(
                            "INSERT OR IGNORE INTO calls (id, session) VALUES (?1, ?2)",
                            params![hash(&[call_id]), id],
                        )?;
                    }
                    let Some(u) = call.usage else { continue };
                    (&call.model, 1, u, call.ts)
                }
                // Nothing says how many calls it covers, or on which days.
                Event::Total { model, usage } => (model, 0, *usage, None),
                _ => continue,
            };
            let ts = ts.unwrap_or(session.updated);
            let day = ts.with_timezone(&Local).date_naive().to_epoch_days();
            daily.entry((day, model)).or_default().add(u);
            match usage.iter_mut().find(|(m, ..)| m == model) {
                Some((_, n, sum)) => {
                    *n += calls;
                    sum.add(u);
                }
                None => usage.push((model, calls, u)),
            }
        }
        if !usage.is_empty() && usage.iter().all(|(_, n, _)| *n == 0) {
            let calls = session.events.iter();
            let calls = calls.filter(|e| matches!(e, Event::Call(_))).count();
            self.conn.execute(
                "INSERT INTO summed VALUES (?1, ?2)",
                params![id, calls as u64],
            )?;
        }
        for (model, n, u) in usage {
            self.conn.execute(
                "INSERT INTO usage VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id,
                    model,
                    n,
                    u.input,
                    u.output,
                    u.cache_read,
                    u.cache_write,
                    u.cache_write_1h
                ],
            )?;
        }
        for ((day, model), u) in daily {
            self.conn.execute(
                "INSERT INTO daily VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id,
                    day,
                    model,
                    u.input,
                    u.output,
                    u.cache_read,
                    u.cache_write,
                    u.cache_write_1h
                ],
            )?;
        }
        let mut insert = self
            .conn
            .prepare_cached("INSERT INTO facts (session, fact) VALUES (?1, ?2)")?;
        for fact in &found.facts {
            insert.execute([id, *fact])?;
        }
        let mut insert = self
            .conn
            .prepare_cached("INSERT INTO reads (session, file, tokens) VALUES (?1, ?2, ?3)")?;
        for (file, tokens) in &found.reads {
            insert.execute(params![id, file, tokens])?;
        }
        let subject = |h: &Hit| finding_hash(project, h.rule, &h.subject);
        let mut insert = self
            .conn
            .prepare_cached("INSERT INTO overlaps VALUES (?1, ?2, ?3, ?4, ?5)")?;
        for o in &found.overlaps {
            let hit = |n: usize| o.hits.get(n).map(|&at| subject(&found.hits[at]));
            insert.execute(params![id, hit(0), hit(1), hit(2), o.carried])?;
        }
        for h in &found.hits {
            self.conn.execute(
                "INSERT INTO hits VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id,
                    h.rule.name(),
                    subject(h),
                    h.count,
                    h.waste.entered,
                    h.waste.carried,
                    h.waste.rewritten,
                    h.ms
                ],
            )?;
        }
        Ok(())
    }
}

/// Cuts the events up to the last call of the leading run of calls that another session owns.
fn drop_copied(conn: &Connection, session: &mut Session, own: Option<i64>) -> Result<()> {
    let mut owner = conn.prepare_cached("SELECT session FROM calls WHERE id = ?1")?;
    let mut cut = 0;
    for (i, event) in session.events.iter().enumerate() {
        let Event::Call(call) = event else { continue };
        let Some(id) = &call.id else { break };
        let found: Option<i64> = owner.query_row([hash(&[id])], |r| r.get(0)).optional()?;
        match found {
            Some(o) if Some(o) != own => cut = i + 1,
            _ => break,
        }
    }
    if cut > 0 {
        // The tools of the last copied call were copied with it.
        while cut < session.events.len() && matches!(session.events[cut], Event::Tool(_)) {
            cut += 1;
        }
        session.events.drain(..cut);
    }
    Ok(())
}
