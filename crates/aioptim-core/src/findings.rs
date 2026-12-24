//! Findings: the same problem seen in several sessions of a project, what it cost, and a fix.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rayon::prelude::*;
use serde::Serialize;

use crate::adapters::{self, Opened, StoreFile};
use crate::config::Config;
use crate::db::{finding_hash, Db, SessionRow};
use crate::model::{estimate_tokens, HarnessId, Session};
use crate::prices::{Prices, Weights};
use crate::redact::redact;
use crate::rules::{self, Group, Hit, RuleId, Waste};
use crate::setup::{self, FileIndex, StaleLine};
use crate::Result;

/// Which sessions to look at.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    /// Only sessions updated since.
    pub since: Option<DateTime<Utc>>,
    /// Only this project and those inside it; from a folder inside a project, that project.
    pub project: Option<PathBuf>,
    /// Only these harnesses; empty means all.
    pub harnesses: Vec<HarnessId>,
    /// How many sessions must show a problem.
    pub min_sessions: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    /// Projects with sessions in the window, the one with the most to save first.
    pub projects: Vec<ProjectReport>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectReport {
    /// Empty when the sessions record no project.
    pub path: String,
    pub harnesses: Vec<HarnessId>,
    /// Sessions the user started; a subagent counts with its parent.
    pub sessions: u32,
    /// Tokens weighted by price; `None` when no session records tokens.
    pub tokens: Option<u64>,
    /// At API prices; `None` when unknown or paid by subscription.
    pub usd: Option<f64>,
    pub active_ms: u64,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Impact {
    High,
    Medium,
    Low,
    /// Neither tokens nor times are recorded.
    Unknown,
}

/// What a fix would have avoided in the window.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Saving {
    /// Weighted by price; `None` when not recorded.
    pub tokens: Option<u64>,
    pub usd: Option<f64>,
    pub ms: u64,
    /// The share of the project's weighted tokens, 0 to 1.
    pub token_share: Option<f64>,
    /// The share of the project's active time, 0 to 1.
    pub time_share: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    /// Stays the same from one run to the next.
    pub id: String,
    pub rule: RuleId,
    pub group: Group,
    pub project: String,
    pub title: String,
    pub why: String,
    /// The rule can't be sure; `possible` says why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub possible: Option<&'static str>,
    pub sessions: u32,
    pub harnesses: Vec<HarnessId>,
    pub impact: Impact,
    pub saving: Saving,
    pub fix: Fix,
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FixKind {
    /// A hook, script, lint rule or CI job.
    Check,
    /// One line that says where to look.
    Pointer,
    /// One line that says what to do.
    Rule,
    /// Advice to the user; there is nothing to write.
    Habit,
}

#[derive(Debug, Clone, Serialize)]
pub struct Fix {
    pub kind: FixKind,
    /// The file to change, relative to the project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// What to do, in a sentence.
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub diff: Vec<LineChange>,
    /// Tokens added to every session (negative when removed).
    pub always_loaded: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "change", content = "line", rename_all = "lowercase")]
pub enum LineChange {
    Add(String),
    Remove(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct Evidence {
    pub harness: HarnessId,
    pub session: String,
    pub date: DateTime<Utc>,
    pub title: Option<String>,
    pub label: String,
}

/// One session alone is enough when it wasted this share of the project's tokens or time.
const COSTLY: f64 = 0.05;
const HIGH: f64 = 0.05;
const MEDIUM: f64 = 0.025;
const EVIDENCE: usize = 5;
const MAX_TITLE: usize = 60;

/// A hit in one session, priced.
#[derive(Clone, Copy)]
struct Seen<'a> {
    row: &'a SessionRow,
    weighted: f64,
    usd: Option<f64>,
    ms: u64,
}

/// What the sessions of a project add up to.
struct Totals {
    weighted: f64,
    has_tokens: bool,
    active_ms: u64,
}

pub(crate) fn report(db: &Db, config: &Config, prices: &Prices, filter: &Filter) -> Result<Report> {
    let rows = db.sessions(filter.since)?;
    let mut projects: BTreeMap<&str, Vec<&SessionRow>> = BTreeMap::new();
    for row in &rows {
        if filter.harnesses.is_empty() || filter.harnesses.contains(&row.harness) {
            projects.entry(&row.project).or_default().push(row);
        }
    }
    if let Some(wanted) = &filter.project {
        // From a folder that no session ran in, such as `src`, show the project around it.
        let inside = |p: &str| !p.is_empty() && Path::new(p).starts_with(wanted);
        let around = projects
            .keys()
            .copied()
            .filter(|p| !p.is_empty() && wanted.starts_with(p))
            .max_by_key(|p| p.len());
        let any_inside = projects.keys().any(|p| inside(p));
        projects.retain(|p, _| {
            if any_inside {
                inside(p)
            } else {
                Some(*p) == around
            }
        });
    }
    let mut reader = Reader {
        db,
        opened: HashMap::new(),
        parsed: HashMap::new(),
        read: HashMap::new(),
    };
    let mut out = vec![];
    for (path, rows) in projects {
        reader.read.clear(); // no session is evidence in two projects
        out.push(project(path, &rows, config, prices, filter, &mut reader)?);
    }
    let saved = |p: &ProjectReport| {
        p.findings
            .iter()
            .filter_map(|f| f.saving.tokens)
            .sum::<u64>()
    };
    out.sort_by(|a, b| saved(b).cmp(&saved(a)).then_with(|| a.path.cmp(&b.path)));
    Ok(Report { projects: out })
}

fn project(
    path: &str,
    rows: &[&SessionRow],
    config: &Config,
    prices: &Prices,
    filter: &Filter,
    reader: &mut Reader,
) -> Result<ProjectReport> {
    let mut totals = Totals {
        weighted: 0.0,
        has_tokens: false,
        active_ms: 0,
    };
    let mut usd = None;
    for row in rows {
        totals.active_ms += row.active_ms;
        for (model, _, usage) in &row.usage {
            let weighted = prices.weights(model).weigh(usage);
            totals.weighted += weighted;
            totals.has_tokens = true;
            add(&mut usd, dollars(row, model, weighted, config, prices));
        }
    }

    let mut groups: BTreeMap<(RuleId, i64), Vec<Seen>> = BTreeMap::new();
    for row in rows {
        let model = main_model(row);
        let weights = prices.weights(model);
        for hit in &row.hits {
            let weighted = weigh(&hit.waste, &weights);
            groups
                .entry((hit.rule, hit.subject))
                .or_default()
                .push(Seen {
                    row,
                    weighted,
                    usd: dollars(row, model, weighted, config, prices),
                    ms: hit.ms,
                });
        }
    }
    let root = Some(Path::new(path)).filter(|p| !path.is_empty() && p.is_dir());
    groups.retain(|_, seen| enough(seen, &totals, filter.min_sessions));
    for seen in groups.values_mut() {
        // The costliest first: those are the ones to show.
        seen.sort_by(|a, b| {
            b.weighted
                .total_cmp(&a.weighted)
                .then_with(|| b.ms.cmp(&a.ms))
        });
    }
    reader.prefetch(
        groups
            .values()
            .flat_map(|seen| seen.iter().take(EVIDENCE).map(|s| s.row)),
    );
    let mut findings = vec![];
    for ((rule, subject), seen) in groups {
        let Some((hit, evidence)) = reader.evidence(path, rule, subject, &seen)? else {
            continue; // every session that shows it is gone
        };
        let (title, why, possible) = describe(&hit);
        findings.push(Finding {
            id: short_id(subject),
            rule,
            group: rule.group(),
            project: path.to_owned(),
            title,
            why,
            possible,
            sessions: roots(&seen),
            harnesses: harnesses(seen.iter().map(|s| s.row)),
            impact: Impact::Unknown,
            saving: saving(&seen, &totals),
            fix: fix(&hit, root),
            evidence,
        });
    }
    if let Some(root) = root {
        findings.extend(stale_files(
            path, root, rows, config, prices, filter, &totals,
        ));
    }
    for f in &mut findings {
        f.impact = impact(&f.saving);
    }
    let rank = |f: &Finding| {
        f.saving
            .token_share
            .unwrap_or(0.0)
            .max(f.saving.time_share.unwrap_or(0.0))
    };
    findings.sort_by(|a, b| {
        rank(b)
            .total_cmp(&rank(a))
            .then_with(|| b.saving.tokens.cmp(&a.saving.tokens))
            .then_with(|| b.sessions.cmp(&a.sessions))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(ProjectReport {
        path: path.to_owned(),
        harnesses: harnesses(rows.iter().copied()),
        sessions: rows
            .iter()
            .map(|r| (r.harness, r.root.as_str()))
            .collect::<HashSet<_>>()
            .len() as u32,
        tokens: totals.has_tokens.then_some(totals.weighted as u64),
        usd,
        active_ms: totals.active_ms,
        findings,
    })
}

/// The model that did most of a session's work.
fn main_model(row: &SessionRow) -> &str {
    row.usage
        .iter()
        .max_by_key(|(_, _, u)| u.context())
        .map_or("", |(m, ..)| m)
}

fn add(sum: &mut Option<f64>, more: Option<f64>) {
    if let Some(more) = more {
        *sum = Some(sum.unwrap_or(0.0) + more);
    }
}

/// Weighted tokens in dollars; `None` for a subscription or a model without a price.
fn dollars(
    row: &SessionRow,
    model: &str,
    weighted: f64,
    config: &Config,
    prices: &Prices,
) -> Option<f64> {
    if config.subscriptions.contains(&row.harness) {
        return None;
    }
    prices.get(model).map(|p| weighted * p.input / 1e6)
}

fn weigh(waste: &Waste, w: &Weights) -> f64 {
    waste.entered as f64 * w.write
        + waste.carried as f64 * w.read
        + waste.rewritten as f64 * (w.write - w.read).max(0.0)
}

fn roots(seen: &[Seen]) -> u32 {
    seen.iter()
        .map(|s| (s.row.harness, s.row.root.as_str()))
        .collect::<HashSet<_>>()
        .len() as u32
}

fn harnesses<'a>(rows: impl Iterator<Item = &'a SessionRow>) -> Vec<HarnessId> {
    let mut out: Vec<HarnessId> = rows.map(|r| r.harness).collect();
    out.sort();
    out.dedup();
    out
}

/// Seen in enough sessions, or costly enough in one.
fn enough(seen: &[Seen], totals: &Totals, min_sessions: u32) -> bool {
    roots(seen) >= min_sessions
        || seen.iter().any(|s| {
            s.weighted >= totals.weighted * COSTLY && s.weighted > 0.0
                || s.ms as f64 >= totals.active_ms as f64 * COSTLY && s.ms > 0
        })
}

fn saving(seen: &[Seen], totals: &Totals) -> Saving {
    let weighted: f64 = seen.iter().map(|s| s.weighted).sum();
    let ms: u64 = seen.iter().map(|s| s.ms).sum();
    let mut usd = None;
    for s in seen {
        add(&mut usd, s.usd);
    }
    Saving {
        tokens: totals.has_tokens.then_some(weighted as u64),
        usd,
        ms,
        token_share: (totals.has_tokens && totals.weighted > 0.0)
            .then(|| (weighted / totals.weighted).min(1.0)),
        time_share: (totals.active_ms > 0).then(|| (ms as f64 / totals.active_ms as f64).min(1.0)),
    }
}

fn impact(s: &Saving) -> Impact {
    if s.token_share.is_none() && s.time_share.is_none() {
        return Impact::Unknown;
    }
    match s
        .token_share
        .unwrap_or(0.0)
        .max(s.time_share.unwrap_or(0.0))
    {
        v if v >= HIGH => Impact::High,
        v if v >= MEDIUM => Impact::Medium,
        _ => Impact::Low,
    }
}

fn short_id(hash: i64) -> String {
    format!("{:08x}", (hash as u64) >> 32)
}

/// Reads sessions again to show what the database only knows as a hash.
struct Reader<'a> {
    db: &'a Db,
    /// Databases copied once for the whole report.
    opened: HashMap<PathBuf, Opened>,
    /// Parsed side by side, not yet looked at.
    parsed: HashMap<i64, Option<Session>>,
    read: HashMap<i64, Option<(Session, Vec<Hit>)>>,
}

impl Reader<'_> {
    /// The hit in the first session that still exists, and the sessions that show it.
    fn evidence(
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

    fn prefetch<'r>(&mut self, rows: impl Iterator<Item = &'r SessionRow>) {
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

    fn session(&mut self, row: &SessionRow) -> Result<Option<&(Session, Vec<Hit>)>> {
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

fn evidence(row: &SessionRow, title: Option<&str>, label: String) -> Evidence {
    Evidence {
        harness: row.harness,
        session: row.session.clone(),
        date: row.updated,
        title: title.map(|t| clip(&redact(t), MAX_TITLE)),
        label,
    }
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max - 1).collect();
    out.push('…');
    out
}

/// The title, the reason, and why it may be wrong.
fn describe(hit: &Hit) -> (String, String, Option<&'static str>) {
    let subject = redact(&hit.subject);
    match hit.rule {
        RuleId::ReRead => (
            format!("Stop re-reading {subject}"),
            "The same lines are read again and again in one session, with no change in between."
                .to_owned(),
            None,
        ),
        RuleId::BigOutput => (
            format!("Shorten the output of `{subject}`"),
            "One result is over 10k tokens, and it is sent again with every later request."
                .to_owned(),
            if subject.starts_with("mcp__") {
                Some("The task may need the whole result, such as a page of instructions.")
            } else {
                hit.shared
                    .then_some("Another command on the same line may have printed most of it.")
            },
        ),
        RuleId::RetryLoop => (
            format!("Fix what makes `{subject}` fail"),
            format!(
                "It fails 3 or more times with the same error, with no edit in between: {}",
                redact(hit.detail.as_deref().unwrap_or("unknown"))
            ),
            None,
        ),
        RuleId::SlowCommand => (
            if runs_hooks(&hit.subject) {
                format!("Speed up the hooks of `{subject}`")
            } else {
                format!("Run less with `{subject}`")
            },
            "It takes over a minute and runs 3 or more times in one session.".to_owned(),
            Some(
                "The time may include other commands on the same line, or waiting for permission.",
            ),
        ),
        RuleId::CacheBreak if hit.subject == "model change" => (
            "Choose the model before the first prompt".to_owned(),
            "Changing the model mid-session writes the whole context to the cache again."
                .to_owned(),
            None,
        ),
        RuleId::CacheBreak => (
            "Keep the session's setup unchanged".to_owned(),
            "The whole context was written to the cache again before the cache expired.".to_owned(),
            Some("The session does not record what changed."),
        ),
        RuleId::StaleLine => (String::new(), String::new(), None), // see `stale_files`
    }
}

/// Git itself is quick: a slow commit or push is its hooks.
fn runs_hooks(command: &str) -> bool {
    matches!(command, "git commit" | "git push")
}

fn fix(hit: &Hit, root: Option<&Path>) -> Fix {
    let subject = redact(&hit.subject);
    let line = |kind, text: &str, line: String| Fix {
        kind,
        target: root.map(|r| setup::instructions_file(r).to_owned()),
        text: text.to_owned(),
        always_loaded: estimate_tokens(&line) as i64,
        diff: vec![LineChange::Add(line)],
    };
    let advice = |kind, text: String| Fix {
        kind,
        target: None,
        text,
        diff: vec![],
        always_loaded: 0,
    };
    match hit.rule {
        RuleId::ReRead => line(
            FixKind::Pointer,
            "Tell the agent how to find its way in this file.",
            format!("`{subject}`: search it for the part you need, then read only those lines."),
        ),
        RuleId::BigOutput if subject.starts_with("mcp__") => line(
            FixKind::Rule,
            "Ask for less in each call.",
            format!("`{subject}`: filter or limit the request to what the task needs."),
        ),
        RuleId::BigOutput if subject.eq_ignore_ascii_case("webfetch") => line(
            FixKind::Rule,
            "Fetch a smaller page.",
            format!(
                "With {subject}, open the page that holds the answer, not a full reference or an index."
            ),
        ),
        RuleId::BigOutput if matches!(&*subject, "Grep" | "Glob" | "LS" | "grep" | "glob" | "list") => line(
            FixKind::Rule,
            "Ask for file names first.",
            format!("With {subject}, name a folder or file type, and list files before content."),
        ),
        RuleId::BigOutput => line(
            FixKind::Rule,
            "Send the output to a file and read the end. A quiet flag is better, if it has one.",
            format!("`{subject}`: write the output to a file, then read the lines you need."),
        ),
        RuleId::RetryLoop => advice(
            FixKind::Check,
            format!(
                "Have `{subject}` start what it needs, or stop at once with the real reason. \
                 A script or a pre-check does this without costing tokens."
            ),
        ),
        RuleId::SlowCommand if runs_hooks(&hit.subject) => advice(
            FixKind::Check,
            "If a Git hook takes the time, have it check only what changed, and leave the full \
             run to CI."
                .to_owned(),
        ),
        RuleId::SlowCommand => line(
            FixKind::Rule,
            "Limit it to what changed.",
            format!("`{subject}`: run it on what you changed, and in full once at the end."),
        ),
        RuleId::CacheBreak if hit.subject == "model change" => advice(
            FixKind::Habit,
            "Pick the model at the start, or open a new session to change it.".to_owned(),
        ),
        RuleId::CacheBreak => advice(
            FixKind::Habit,
            "Set up MCP servers, tools and the model before you start, and leave them alone."
                .to_owned(),
        ),
        RuleId::StaleLine => advice(FixKind::Rule, String::new()),
    }
}

/// Agent files that name paths that no longer exist, for the sessions that load them.
fn stale_files(
    path: &str,
    root: &Path,
    rows: &[&SessionRow],
    config: &Config,
    prices: &Prices,
    filter: &Filter,
    totals: &Totals,
) -> Vec<Finding> {
    let mut index = FileIndex::default();
    let mut files: BTreeMap<PathBuf, Vec<HarnessId>> = BTreeMap::new();
    for harness in harnesses(rows.iter().copied()) {
        for file in setup::loaded_files(root, harness) {
            files.entry(file).or_default().push(harness);
        }
    }
    let mut out = vec![];
    for (file, loaded_by) in files {
        let lines = setup::stale_lines(root, &file, &mut index);
        if lines.is_empty() {
            continue;
        }
        let tokens: u64 = lines.iter().map(StaleLine::tokens).sum();
        let seen: Vec<Seen> = rows
            .iter()
            .filter(|r| loaded_by.contains(&r.harness))
            .map(|row| {
                let model = main_model(row);
                let calls: u64 = row.usage.iter().map(|(_, n, _)| n).sum();
                let waste = Waste {
                    entered: if calls > 0 { tokens } else { 0 },
                    carried: tokens * calls.saturating_sub(1),
                    rewritten: 0,
                };
                let weighted = weigh(&waste, &prices.weights(model));
                Seen {
                    row,
                    weighted,
                    usd: dollars(row, model, weighted, config, prices),
                    ms: 0,
                }
            })
            .collect();
        if roots(&seen) < filter.min_sessions {
            continue;
        }
        let name = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let count: usize = lines.iter().map(|l| l.paths.len()).sum();
        let (paths, exist) = if count == 1 {
            ("path", "does")
        } else {
            ("paths", "do")
        };
        out.push(stale_finding(
            path, &name, &lines, count, paths, exist, &seen, totals,
        ));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn stale_finding(
    path: &str,
    name: &str,
    lines: &[StaleLine],
    count: usize,
    paths: &str,
    exist: &str,
    seen: &[Seen],
    totals: &Totals,
) -> Finding {
    let mut diff = vec![];
    let mut change: i64 = 0;
    let mut unresolved = vec![];
    for l in lines {
        match &l.corrected {
            Some(new) => {
                change += estimate_tokens(new) as i64 - l.tokens() as i64;
                diff.push(LineChange::Remove(redact(&l.text).into_owned()));
                diff.push(LineChange::Add(redact(new).into_owned()));
            }
            None => unresolved.push(format!("line {} ({})", l.number, l.paths.join(", "))),
        }
    }
    let text = match (diff.is_empty(), unresolved.is_empty()) {
        (_, true) => "Point to where the files are now.".to_owned(),
        (true, false) => format!("Correct or remove {}.", unresolved.join("; ")),
        (false, false) => format!(
            "Point to where the files are now. Then correct or remove {}.",
            unresolved.join("; ")
        ),
    };
    Finding {
        id: short_id(finding_hash(path, RuleId::StaleLine, name)),
        rule: RuleId::StaleLine,
        group: Group::Steering,
        project: path.to_owned(),
        title: format!("Fix {count} {paths} in {name} that {exist} not exist"),
        why: "Agents are sent to files that are not there, in every session that loads this file."
            .to_owned(),
        possible: None,
        sessions: roots(seen),
        harnesses: harnesses(seen.iter().map(|s| s.row)),
        impact: Impact::Unknown,
        saving: saving(seen, totals),
        fix: Fix {
            kind: FixKind::Rule,
            target: Some(name.to_owned()),
            text,
            diff,
            always_loaded: change,
        },
        evidence: seen
            .iter()
            .filter(|s| s.row.session == s.row.root)
            .take(EVIDENCE)
            .map(|s| evidence(s.row, None, "loaded".to_owned()))
            .collect(),
    }
}
