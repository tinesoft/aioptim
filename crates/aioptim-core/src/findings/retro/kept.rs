//! A project's last retro, as a file, and the findings it adds to the project's.

use std::collections::HashSet;
use std::io::{self, Write};
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::answer::{place, Checked, Rewrite, STANDARDS};
use super::{path, Retro, RetroRequest, Verdict};
use crate::apply::files;
use crate::db::{finding_hash, SessionRow};
use crate::findings::{evidence, short_id, Finding, Reader, Said, Scope, Seen, EVIDENCE};
use crate::fix::{Change, Fix, FixKind};
use crate::model::{estimate_tokens, HarnessId};
use crate::rules::RuleId;
use crate::Result;

/// Harnesses and rules go by their names, so a file from another version can still be read.
#[derive(Serialize, Deserialize)]
pub(super) struct Kept {
    project: String,
    harness: String,
    at: DateTime<Utc>,
    findings: Vec<KeptFinding>,
    verdicts: Vec<KeptVerdict>,
    dropped: u32,
}

#[derive(Serialize, Deserialize)]
struct KeptFinding {
    rule: String,
    title: String,
    why: String,
    fix: String,
    edits: Vec<Rewrite>,
    /// The harness and the id of each session it cites.
    sessions: Vec<(String, String)>,
}

#[derive(Serialize, Deserialize)]
struct KeptVerdict {
    finding: String,
    confirmed: bool,
    why: String,
}

impl Kept {
    pub fn new(
        request: &RetroRequest,
        harness: HarnessId,
        checked: Checked,
        at: DateTime<Utc>,
    ) -> Kept {
        let findings = checked.findings.into_iter().map(|f| KeptFinding {
            rule: f.rule.name().to_owned(),
            title: f.title,
            why: f.why,
            fix: f.fix,
            edits: f.edits,
            sessions: f
                .sessions
                .into_iter()
                .map(|(h, id)| (h.code().to_owned(), id))
                .collect(),
        });
        let verdicts = checked.verdicts.into_iter().map(|v| KeptVerdict {
            finding: v.finding,
            confirmed: v.confirmed,
            why: v.why,
        });
        Kept {
            project: request.project.clone(),
            harness: harness.code().to_owned(),
            at,
            findings: findings.collect(),
            verdicts: verdicts.collect(),
            dropped: checked.dropped,
        }
    }

    /// `None` when there is none, or it can't be read.
    pub fn read(path: &Path) -> io::Result<Option<Kept>> {
        let bytes = files::read(path)?;
        Ok(bytes.and_then(|b| serde_json::from_slice(&b).ok()))
    }

    /// Replaces the file in one step. Only the user can open it.
    pub fn save(&self, path: &Path) -> Result<()> {
        let folder = path.parent().unwrap_or(Path::new("."));
        if !folder.exists() {
            files::private_folder(folder)?;
        }
        let mut temp = tempfile::NamedTempFile::new_in(folder)?;
        temp.write_all(&serde_json::to_vec_pretty(self).map_err(io::Error::from)?)?;
        temp.as_file().sync_all()?;
        temp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    pub fn summary(&self) -> Option<Retro> {
        let confirmed = self.verdicts.iter().filter(|v| v.confirmed).count() as u32;
        Some(Retro {
            project: self.project.clone(),
            harness: HarnessId::from_code(&self.harness)?,
            at: self.at,
            added: self.findings.len() as u32,
            confirmed,
            dismissed: self.verdicts.len() as u32 - confirmed,
            dropped: self.dropped,
        })
    }
}

impl<'a> Scope<'a> {
    /// Adds what the project's last retro found, and its verdicts on the rules' findings.
    pub(in crate::findings) fn add_retro(
        &self,
        found: &mut Vec<Finding>,
        reader: &mut Reader,
    ) -> Result<()> {
        if self.global || self.path.is_empty() {
            return Ok(());
        }
        let Some(kept) = Kept::read(&path(&self.setting.core.env, self.path))? else {
            return Ok(());
        };
        for v in kept.verdicts {
            let doubted = found.iter_mut().find(|f| f.id == v.finding);
            let Some(f) = doubted.filter(|f| f.doubt.is_some()) else {
                continue;
            };
            f.retro = Some(if v.confirmed {
                f.possible = None;
                Verdict::Confirmed { why: v.why }
            } else {
                Verdict::Dismissed { why: v.why }
            });
        }
        for f in kept.findings {
            found.extend(self.kept_finding(f, reader)?);
        }
        Ok(())
    }

    /// `None` when it is out of date: the sessions it cites are gone, or the lines it changes.
    fn kept_finding(&self, f: KeptFinding, reader: &mut Reader) -> Result<Option<Finding>> {
        let Some(rule) = RuleId::from_name(&f.rule).filter(|r| r.is_retro()) else {
            return Ok(None);
        };
        let subject = subject(&f);
        let id = short_id(finding_hash(self.path, rule, &subject));
        let edits = match self.edits(&f.edits) {
            Some(edits) => edits,
            None if self.setting.applied.contains_key(&id) => vec![],
            None => return Ok(None),
        };
        let kind = match rule {
            RuleId::VagueStart => FixKind::Habit,
            RuleId::MissingAccess => FixKind::Pointer,
            _ => FixKind::Rule,
        };
        let loaded: i64 = f.edits.iter().map(always_loaded).sum();
        let fix = Fix::new(kind, f.fix.as_str()).loads(loaded);
        let fix = edits
            .into_iter()
            .fold(fix, |fix, (file, change)| fix.edit(file, change));

        let cited: HashSet<(&str, &str)> = f
            .sessions
            .iter()
            .map(|(h, id)| (h.as_str(), id.as_str()))
            .collect();
        let rows = self.rows.iter().copied();
        let mine: Vec<&SessionRow> = rows
            .filter(|r| match cited.is_empty() {
                true => r.session == r.root, // every session loads the file
                false => cited.contains(&(r.harness.code(), r.session.as_str())),
            })
            .collect();
        let label = if cited.is_empty() { "loaded" } else { "cited" };
        let mut shown = vec![];
        for row in mine.iter().take(EVIDENCE) {
            let session = reader.session(row)?;
            if let Some((session, _)) = session {
                let title = session.title.as_deref();
                shown.push(evidence(row, title, label.to_owned()));
            }
        }
        if shown.is_empty() {
            return Ok(None);
        }
        // Lines that go save their tokens in every session. The rest is worth something nobody
        // counted.
        let seen: Vec<Seen> = if loaded < 0 {
            let tokens = loaded.unsigned_abs();
            let rows = self.rows.iter();
            rows.map(|r| self.seen(r, self.loaded(r, tokens), 0))
                .collect()
        } else {
            mine.iter().map(|r| self.seen(r, None, 0)).collect()
        };
        let said = Said {
            title: f.title,
            why: f.why,
            possible: None,
            fix,
        };
        let mut finding = self.finding(rule, &subject, said, &seen, shown);
        finding.claim.loaded = seen.iter().map(|s| (s.row.id, s.weighted)).collect();
        for e in &f.edits {
            let lines = (e.first..).zip(&e.old);
            let lines = lines.map(|(n, l)| (e.file.clone(), n, estimate_tokens(l) + 1));
            finding.claim.lines.extend(lines);
        }
        finding.retro = Some(Verdict::Found);
        Ok(Some(finding))
    }

    /// The rewrites for the files as they are now. `None` when one can't be made any more.
    fn edits(&self, rewrites: &[Rewrite]) -> Option<Vec<(String, Change)>> {
        let mut out = vec![];
        for e in rewrites {
            let text = std::fs::read_to_string(self.root?.join(&e.file)).unwrap_or_default();
            let change = if e.old.is_empty() {
                if place(&text, 0, &e.new).is_some() {
                    return None; // it says so already
                }
                Change::Append {
                    lines: e.new.clone(),
                }
            } else {
                Change::ReplaceLines {
                    first: place(&text, e.first, &e.old)?,
                    old: e.old.clone(),
                    new: e.new.clone(),
                }
            };
            out.push((e.file.clone(), change));
        }
        Some(out)
    }
}

/// What it is about, the same in the next retro when that finds the same.
fn subject(f: &KeptFinding) -> String {
    let old = |e: &Rewrite| format!("{}\n{}", e.file, e.old.join("\n"));
    match f.edits.iter().all(|e| e.old.is_empty()) {
        true => f.title.to_lowercase(),
        false => f.edits.iter().map(old).collect::<Vec<_>>().join("\n"),
    }
}

/// Tokens a rewrite adds to every session.
fn always_loaded(e: &Rewrite) -> i64 {
    let size = |lines: &[String]| match lines.is_empty() {
        true => 0,
        false => estimate_tokens(&lines.join("\n")) as i64,
    };
    match e.file.as_str() {
        STANDARDS => 0,
        _ => size(&e.new) - size(&e.old),
    }
}
