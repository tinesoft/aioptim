//! Reads the sessions behind a finding again, for its evidence.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use super::{evidence, Evidence, Seen, EVIDENCE};
use crate::adapters::{self, Opened, StoreFile};
use crate::db::{finding_hash, Db, SessionRow};
use crate::model::Session;
use crate::rules::{self, Hit, RuleId};
use crate::Result;

/// Reads sessions again to show what the database only knows as a hash.
pub(super) struct Reader<'a> {
    db: &'a Db,
    /// Databases copied once for the whole report.
    opened: HashMap<PathBuf, Opened>,
    /// Parsed side by side, not yet looked at.
    parsed: HashMap<i64, Option<Session>>,
    pub read: HashMap<i64, Option<(Session, Vec<Hit>)>>,
}

impl<'a> Reader<'a> {
    pub fn new(db: &'a Db) -> Reader<'a> {
        Reader {
            db,
            opened: HashMap::new(),
            parsed: HashMap::new(),
            read: HashMap::new(),
        }
    }

    /// The hit in the first session that still exists, and the sessions that show it.
    pub fn evidence(
        &mut self,
        project: &str,
        rule: RuleId,
        subject: i64,
        seen: &[Seen],
    ) -> Result<Option<(Hit, Vec<Evidence>)>> {
        let mut first = None;
        let mut out = vec![];
        for s in seen {
            if out.len() == EVIDENCE {
                break;
            }
            let Some((session, hits)) = self.session(s.row)? else {
                continue;
            };
            let hit = hits
                .iter()
                .find(|h| h.rule == rule && finding_hash(project, rule, &h.subject) == subject);
            if let Some(hit) = hit {
                out.push(evidence(s.row, session.title.as_deref(), hit.label.clone()));
                first.get_or_insert_with(|| hit.clone());
            }
        }
        Ok(first.map(|hit| (hit, out)))
    }

    pub fn prefetch<'r>(&mut self, rows: impl Iterator<Item = &'r SessionRow>) {
        let mut wanted: Vec<&SessionRow> =
            rows.filter(|r| !self.read.contains_key(&r.id)).collect();
        wanted.sort_by_key(|r| r.id);
        wanted.dedup_by_key(|r| r.id);
        self.parse(&wanted);
    }

    /// Reads sessions from their stores, each store file once. `None` when the harness has
    /// deleted one.
    fn parse(&mut self, rows: &[&SessionRow]) {
        let mut files: BTreeMap<&Path, Vec<&SessionRow>> = BTreeMap::new();
        for row in rows {
            files.entry(&row.path).or_default().push(row);
        }
        let temp = self.db.snapshots();
        for path in files.keys() {
            if !self.opened.contains_key(*path) {
                let file = StoreFile::at(path.to_path_buf());
                if file.sqlite {
                    self.opened.insert(path.to_path_buf(), file.open(&temp));
                }
            }
        }
        let opened = &self.opened;
        let read = |(path, rows): (&&Path, &Vec<&SessionRow>)| {
            let adapter = adapters::adapter(rows[0].harness)?;
            let ids = rows.iter().map(|r| r.session.as_str()).collect();
            let file = match opened.get(*path) {
                Some(opened) => opened.read(adapter, Some(&ids)),
                None => StoreFile::file(path.to_path_buf())
                    .open(&temp)
                    .read(adapter, Some(&ids)),
            };
            Some(
                file.sessions
                    .into_iter()
                    .map(|s| ((path.to_path_buf(), s.key.id.clone()), s))
                    .collect::<Vec<_>>(),
            )
        };
        let mut found: HashMap<(PathBuf, String), Session> =
            files.par_iter().filter_map(read).flatten().collect();
        for row in rows {
            let session = found.remove(&(row.path.clone(), row.session.clone()));
            self.parsed.insert(row.id, session);
        }
    }

    pub fn session(&mut self, row: &SessionRow) -> Result<Option<&(Session, Vec<Hit>)>> {
        if !self.read.contains_key(&row.id) {
            if !self.parsed.contains_key(&row.id) {
                self.parse(&[row]);
            }
            let mut found = self.parsed.remove(&row.id).flatten();
            if let Some(session) = &mut found {
                self.db.drop_copied(session, Some(row.id))?;
            }
            let found = found.map(|s| {
                let hits = rules::detect(&s);
                (s, hits)
            });
            self.read.insert(row.id, found);
        }
        Ok(self.read[&row.id].as_ref())
    }
}
