//! Findings: the same problem seen in several sessions of a project, what it cost, and a fix.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rayon::prelude::*;
use serde::Serialize;

use crate::adapters::{self, Opened, StoreFile};
use crate::apply::{self, Backups};
use crate::config::Config;
use crate::db::{finding_hash, Db, SessionRow};
use crate::facts::Fact;
use crate::fix::{Change, Fix};
use crate::model::{estimate_tokens, HarnessId, Session};
use crate::prices::{Prices, Weights};
use crate::redact::redact;
use crate::rules::{self, Group, Hit, RuleId, Waste};
use crate::setup;
use crate::{Env, Result};

mod describe;
mod measure;
mod retro;
mod sessions;
mod setup_rules;
mod spend;
mod total;

use describe::{describe, fix, stronger};
pub use measure::{AppliedFix, FixResult, ENOUGH_SESSIONS};
pub(crate) use retro::{estimate_retro, finish_retro, last_retro, prepare_retro};
pub use retro::{is_retro_folder, Retro, RetroEstimate, RetroRequest, Verdict, RETRO_FOLDER};
pub(crate) use sessions::sessions;
pub use sessions::{Activity, SessionReport};
pub(crate) use spend::spend;
pub use spend::{HarnessSpend, ProjectSpend, Spend};
use total::Claim;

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
    /// What all open findings save together: each token and each second counts once.
    pub saving: Saving,
    /// What to change in the user's own setup, which every project shares. Its `path` is empty
    /// and its totals are those of all projects. `None` when only one project was asked for, or
    /// when there is no session.
    pub global: Option<ProjectReport>,
}

impl Report {
    /// Every finding: those of the projects, then those of the user's own setup.
    pub fn findings(&self) -> impl Iterator<Item = &Finding> {
        let all = self.projects.iter().chain(&self.global);
        all.flat_map(|p| &p.findings)
    }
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
    /// What the open findings save together: each token and each second counts once.
    pub saving: Saving,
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

impl Impact {
    /// `medium`, as JSON spells it.
    pub fn name(self) -> &'static str {
        match self {
            Impact::High => "high",
            Impact::Medium => "medium",
            Impact::Low => "low",
            Impact::Unknown => "unknown",
        }
    }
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
    /// Empty for a finding about the user's own setup.
    pub project: String,
    /// It is about the user's own setup, so its fix changes every project.
    pub global: bool,
    pub title: String,
    pub why: String,
    /// The rule can't be sure; `possible` says why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub possible: Option<&'static str>,
    /// The same, also when a retro has confirmed it since.
    #[serde(skip)]
    pub(crate) doubt: Option<&'static str>,
    pub sessions: u32,
    pub harnesses: Vec<HarnessId>,
    pub impact: Impact,
    pub saving: Saving,
    pub fix: Fix,
    /// What the last retro of the project said about it. A confirmed finding isn't `possible` any
    /// more, and a dismissed one isn't open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retro: Option<Verdict>,
    /// The last fix applied for it. When that one failed, `fix` is what to try next.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied: Option<AppliedFix>,
    pub evidence: Vec<Evidence>,
    /// What `saving` adds up, so that totals count nothing twice.
    #[serde(skip)]
    pub(crate) claim: Claim,
}

impl Finding {
    /// Whether there is still something to do: no fix was applied, or the last one failed, and the
    /// retro didn't dismiss it.
    pub fn is_open(&self) -> bool {
        !self.is_applied() && !self.is_dismissed()
    }

    /// Whether its fix is applied, and didn't fail.
    pub fn is_applied(&self) -> bool {
        self.applied.as_ref().is_some_and(|a| !a.failed())
    }

    pub fn is_dismissed(&self) -> bool {
        matches!(self.retro, Some(Verdict::Dismissed { .. }))
    }

    /// The same finding without the titles of its sessions and what it quotes from them.
    pub fn without_excerpts(mut self) -> Finding {
        let (title, why) = describe::without_quotes(self.rule, &self.title, &self.why);
        if let Some(brief) = &mut self.fix.brief {
            *brief = brief.replace(&self.title, &title).replace(&self.why, &why);
        }
        (self.title, self.why) = (title, why);
        self.applied = self.applied.map(AppliedFix::without_excerpts);
        for e in &mut self.evidence {
            e.title = None;
        }
        self
    }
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
    /// The harness recorded what `weighted` needs. When it didn't, that is 0.
    known: bool,
    weighted: f64,
    usd: Option<f64>,
    ms: u64,
}

/// What the sessions of a project add up to.
#[derive(Default)]
struct Totals {
    weighted: f64,
    has_tokens: bool,
    usd: Option<f64>,
    active_ms: u64,
}

/// What every scope shares.
struct Setting<'a> {
    env: &'a Env,
    db: &'a Db,
    config: &'a Config,
    prices: &'a Prices,
    /// See `Db::repeated_reads`.
    repeated: &'a HashMap<i64, (u64, u64)>,
    /// The last fix applied for each finding, by the finding's id.
    applied: HashMap<String, AppliedFix>,
}

impl<'a> Setting<'a> {
    /// The share of a session that the cheaper model of the same maker would have saved; `None`
    /// when its model isn't costly.
    fn cheaper(&self, model: &str) -> Option<f64> {
        let (_, cheaper) = self.prices.cheaper(model)?;
        let own = self.prices.get(model)?;
        Some(1.0 - cheaper.input / own.input)
    }

    fn scope(
        &'a self,
        path: &'a str,
        rows: &'a [&'a SessionRow],
        global: bool,
        min_sessions: u32,
    ) -> Scope<'a> {
        Scope {
            setting: self,
            min_sessions,
            path,
            root: Some(Path::new(path)).filter(|p| !path.is_empty() && p.is_dir()),
            global,
            rows,
            totals: Totals::of(rows, self.config, self.prices),
        }
    }
}

/// A project, or all of them for the user's own setup, with what the rules need to know.
struct Scope<'a> {
    setting: &'a Setting<'a>,
    min_sessions: u32,
    /// Empty for the user's own setup.
    path: &'a str,
    /// The project's folder, when it still exists.
    root: Option<&'a Path>,
    global: bool,
    rows: &'a [&'a SessionRow],
    totals: Totals,
}

/// What a finding says, before it is priced and ranked.
struct Said {
    title: String,
    why: String,
    possible: Option<&'static str>,
    fix: Fix,
}

/// Every applied fix with its result, the newest first.
pub(crate) fn applied(
    env: &Env,
    db: &Db,
    config: &Config,
    prices: &Prices,
) -> Result<Vec<AppliedFix>> {
    let records = Backups::new(env).records()?;
    let Some(oldest) = measure::oldest(&records) else {
        return Ok(vec![]);
    };
    let setting = Setting {
        env,
        db,
        config,
        prices,
        repeated: &db.repeated_reads()?,
        applied: HashMap::new(),
    };
    let mut out = measure::measure(&setting, records, &db.sessions(Some(oldest))?)?;
    out.reverse();
    Ok(out)
}

pub(crate) fn report(
    env: &Env,
    db: &Db,
    config: &Config,
    prices: &Prices,
    filter: &Filter,
) -> Result<Report> {
    let records = Backups::new(env).records()?;
    // Applied fixes can need older sessions than the findings do.
    let oldest = filter
        .since
        .map(|since| measure::oldest(&records).map_or(since, |o| o.min(since)));
    let all = db.sessions(oldest)?;
    let repeated = db.repeated_reads()?;
    let mut setting = Setting {
        env,
        db,
        config,
        prices,
        repeated: &repeated,
        applied: HashMap::new(),
    };
    let applied = measure::measure(&setting, records, &all)?;
    // The newest comes last, and replaces the ones before it.
    setting.applied = applied
        .into_iter()
        .map(|a| (a.finding.clone(), a))
        .collect();
    let rows: Vec<&SessionRow> = of_harnesses(&all, filter)
        .into_iter()
        .filter(|r| filter.since.is_none_or(|since| r.updated >= since))
        .collect();
    let projects = by_project(&rows, filter);
    let mut reader = Reader::new(db);
    let scope = |path, rows, global| setting.scope(path, rows, global, filter.min_sessions);
    let shared = in_several_projects(&rows);
    let mut out = vec![];
    for (path, rows) in &projects {
        reader.read.clear(); // no session is evidence in two projects
        out.push(scope(path, rows, false).report(&shared, &mut reader)?);
    }
    reader.read.clear();
    let mut global = match filter.project {
        None if !rows.is_empty() => Some(scope("", &rows, true).report(&shared, &mut reader)?),
        _ => None,
    };
    let by_saving = |a: &ProjectReport, b: &ProjectReport| b.saving.tokens.cmp(&a.saving.tokens);
    out.sort_by(|a, b| by_saving(a, b).then_with(|| a.path.cmp(&b.path)));
    let all = out.iter().chain(&global).flat_map(|p| &p.findings);
    let open = all.filter(|f| f.is_open()).map(|f| &f.claim);
    let totals = Totals::of(&rows, config, prices);
    let saving = total::total(&setting, &rows, &totals, open);
    // Only the totals need them.
    for p in out.iter_mut().chain(&mut global) {
        p.findings
            .iter_mut()
            .for_each(|f| f.claim = Claim::default());
    }
    Ok(Report {
        projects: out,
        saving,
        global,
    })
}

/// The sessions of the harnesses asked for.
fn of_harnesses<'a>(rows: &'a [SessionRow], filter: &Filter) -> Vec<&'a SessionRow> {
    rows.iter()
        .filter(|r| filter.harnesses.is_empty() || filter.harnesses.contains(&r.harness))
        .collect()
}

/// The sessions by project, of the projects asked for.
fn by_project<'a>(
    rows: &[&'a SessionRow],
    filter: &Filter,
) -> BTreeMap<&'a str, Vec<&'a SessionRow>> {
    let mut projects: BTreeMap<&str, Vec<&SessionRow>> = BTreeMap::new();
    for row in rows {
        projects.entry(&row.project).or_default().push(row);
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
    projects
}

/// The subjects that sessions of several projects share: those belong to the user's own setup.
fn in_several_projects(rows: &[&SessionRow]) -> HashSet<i64> {
    let mut seen: HashMap<i64, &str> = HashMap::new();
    let mut out = HashSet::new();
    for row in rows {
        for hit in row.hits.iter().filter(|h| h.rule.spans_projects()) {
            if *seen.entry(hit.subject).or_insert(&row.project) != row.project {
                out.insert(hit.subject);
            }
        }
    }
    out
}

impl Totals {
    fn of(rows: &[&SessionRow], config: &Config, prices: &Prices) -> Totals {
        let mut out = Totals::default();
        for row in rows {
            out.active_ms += row.active_ms;
            for (model, _, usage) in &row.usage {
                let weighted = prices.weights(model).weigh(usage);
                out.weighted += weighted;
                out.has_tokens = true;
                add(&mut out.usd, dollars(row, model, weighted, config, prices));
            }
        }
        out
    }
}

type Groups<'a> = BTreeMap<(RuleId, i64), Vec<Seen<'a>>>;

impl<'a> Scope<'a> {
    fn report(&self, shared: &HashSet<i64>, reader: &mut Reader) -> Result<ProjectReport> {
        let mut findings = self.setup_findings()?;
        if !self.global {
            findings.extend(self.repeated_reads()?);
        }
        let (mut groups, folded) = self.groups(shared);
        // The doc that would have ended a search says more than the search.
        for f in &findings {
            for folder in &f.explains {
                groups.remove(&(
                    RuleId::LongSearch,
                    finding_hash(self.path, RuleId::LongSearch, folder),
                ));
            }
        }
        reader.prefetch(
            groups
                .values()
                .flat_map(|seen| seen.iter().take(EVIDENCE).map(|s| s.row)),
        );
        let mut found: Vec<Finding> = findings.drain(..).map(|f| f.finding).collect();
        for ((rule, subject), seen) in groups {
            let Some((hit, evidence)) = reader.evidence(self.path, rule, subject, &seen)? else {
                continue; // every session that shows it is gone
            };
            let (title, why, possible) = describe(&hit, self);
            let Some(fix) = fix(&hit, self, &seen) else {
                continue; // it is already done
            };
            let said = Said {
                title,
                why,
                possible,
                fix,
            };
            let mut finding = self.finding(rule, &hit.subject, said, &seen, evidence);
            let same = folded.get(&subject).into_iter().flatten().chain([&subject]);
            finding.claim.hits = same
                .flat_map(|subject| seen.iter().map(|s| (s.row.id, *subject)))
                .collect();
            found.push(finding);
        }
        self.add_retro(&mut found, reader)?;
        found.retain(|f| !self.setting.config.ignored.contains(&f.id));
        found.retain_mut(|f| self.pays(f));
        for f in &mut found {
            f.impact = impact(&f.saving);
        }
        let rank = |f: &Finding| {
            f.saving
                .token_share
                .unwrap_or(0.0)
                .max(f.saving.time_share.unwrap_or(0.0))
        };
        found.sort_by(|a, b| {
            b.is_open()
                .cmp(&a.is_open())
                .then_with(|| rank(b).total_cmp(&rank(a)))
                .then_with(|| b.saving.tokens.cmp(&a.saving.tokens))
                .then_with(|| b.sessions.cmp(&a.sessions))
                .then_with(|| a.id.cmp(&b.id))
        });
        let open = found.iter().filter(|f| f.is_open()).map(|f| &f.claim);
        let saving = total::total(self.setting, self.rows, &self.totals, open);
        Ok(ProjectReport {
            saving,
            path: self.path.to_owned(),
            harnesses: harnesses(self.rows.iter().copied()),
            sessions: self
                .rows
                .iter()
                .map(|r| (r.harness, r.root.as_str()))
                .collect::<HashSet<_>>()
                .len() as u32,
            tokens: self
                .totals
                .has_tokens
                .then_some(self.totals.weighted as u64),
            usd: self.totals.usd,
            active_ms: self.totals.active_ms,
            findings: found,
        })
    }

    /// The hits of the sessions, by rule and subject, that are enough for a finding, and the
    /// subjects that were folded into another one.
    fn groups(&self, shared: &HashSet<i64>) -> (Groups<'a>, HashMap<i64, Vec<i64>>) {
        let mut groups: Groups = BTreeMap::new();
        for row in self.rows {
            let model = main_model(row);
            let weights = self.setting.prices.weights(model);
            for hit in &row.hits {
                let across = hit.rule.spans_projects() && shared.contains(&hit.subject);
                if self.global != across {
                    continue;
                }
                let weighted = match hit.rule {
                    RuleId::OversizedModel => match self.oversized(model, row) {
                        Some(saved) => Some(saved),
                        None => continue,
                    },
                    // Nobody knows what the work before a correction cost.
                    RuleId::RepeatedCorrection => None,
                    _ => Some(weigh(&hit.waste, &weights)),
                };
                let seen = self.seen(row, weighted, hit.ms);
                groups
                    .entry((hit.rule, hit.subject))
                    .or_default()
                    .push(seen);
            }
        }
        groups.retain(|(rule, _), seen| self.enough(*rule, seen));
        let folded = fold(&mut groups);
        for seen in groups.values_mut() {
            costliest_first(seen);
        }
        (groups, folded)
    }

    /// What a cheaper model would have saved in a session; `None` when its model isn't costly.
    fn oversized(&self, model: &str, row: &SessionRow) -> Option<f64> {
        let cheaper = self.setting.cheaper(model)?;
        let total: f64 = row
            .usage
            .iter()
            .map(|(m, _, u)| self.setting.prices.weights(m).weigh(u))
            .sum();
        Some(total * cheaper)
    }

    /// `weighted` is `None` when the session doesn't record what it takes to know it.
    fn seen(&self, row: &'a SessionRow, weighted: impl Into<Option<f64>>, ms: u64) -> Seen<'a> {
        let weighted = weighted.into().filter(|_| !row.usage.is_empty());
        Seen {
            row,
            known: weighted.is_some(),
            weighted: weighted.unwrap_or(0.0),
            usd: weighted.and_then(|w| {
                dollars(
                    row,
                    main_model(row),
                    w,
                    self.setting.config,
                    self.setting.prices,
                )
            }),
            ms,
        }
    }

    /// Seen in enough sessions, or costly enough in one.
    fn enough(&self, rule: RuleId, seen: &[Seen]) -> bool {
        let share = |s: &Seen| {
            s.weighted >= self.totals.weighted * COSTLY && s.weighted > 0.0
                || s.ms as f64 >= self.totals.active_ms as f64 * COSTLY && s.ms > 0
        };
        roots(seen) >= rule.min_sessions().max(self.min_sessions)
            || rule.shows_alone() && seen.iter().any(share)
    }

    fn finding(
        &self,
        rule: RuleId,
        subject: &str,
        said: Said,
        seen: &[Seen],
        evidence: Vec<Evidence>,
    ) -> Finding {
        let id = short_id(finding_hash(self.path, rule, subject));
        let applied = self.setting.applied.get(&id).cloned();
        // A line that didn't help isn't written again.
        let next = applied
            .as_ref()
            .filter(|a| a.failed() && a.is_line())
            .and_then(|a| stronger(rule, &said, &a.files));
        let mut fix = next.unwrap_or(said.fix);
        fix.global = self.global || apply::is_global(self.path, &fix);
        // Whatever a rule put in them.
        let [title, why] = [said.title, said.why].map(|text| redact(&text).into_owned());
        Finding {
            id,
            retro: None,
            applied,
            rule,
            group: rule.group(),
            project: self.path.to_owned(),
            global: self.global,
            fix: fix.finish(&title, &why),
            title,
            why,
            possible: said.possible,
            doubt: said.possible,
            sessions: roots(seen),
            harnesses: harnesses(seen.iter().map(|s| s.row)),
            impact: Impact::Unknown,
            saving: saving(seen, &self.totals),
            evidence,
            claim: Claim::default(),
        }
    }

    /// Takes the cost of a new line in every session off the saving. False when the line would
    /// cost more tokens than it saves, and saves no time.
    fn pays(&self, f: &mut Finding) -> bool {
        let (line, link) = self.cost(&f.fix);
        let (Some(saved), true) = (f.saving.tokens, line + link > 0.0) else {
            return true;
        };
        if saved == 0 {
            return true; // its worth isn't in tokens
        }
        let saved = saved as f64;
        f.claim.cost = line.min(saved);
        f.claim.link = link.min(saved - f.claim.cost);
        let left = saved - f.claim.cost - f.claim.link;
        f.saving.tokens = Some(left as u64);
        f.saving.usd = f.saving.usd.map(|usd| usd * left / saved);
        f.saving.token_share = f.saving.token_share.map(|s| s * left / saved);
        if self.rows.iter().any(|r| r.summed.is_some()) {
            f.fix.text.push_str(
                " The line may cost more than is counted here: some sessions record a sum of \
                 their tokens, not each call.",
            );
        }
        left > 0.0 || f.saving.ms > 0
    }

    /// The weighted cost of what a fix adds to the sessions: its own line, and an `AGENTS.md` that
    /// Claude Code then loads.
    fn cost(&self, fix: &Fix) -> (f64, f64) {
        let of = |tokens: i64, harness: Option<HarnessId>| -> f64 {
            let rows = self.rows.iter();
            let rows = rows.filter(|r| tokens > 0 && harness.is_none_or(|h| h == r.harness));
            rows.filter_map(|r| self.loaded(r, tokens as u64)).sum()
        };
        (
            of(fix.always_loaded - fix.linked, None),
            of(fix.linked, Some(HarnessId::Cla)),
        )
    }

    /// The weighted cost of text that a session loads from its first call to its last; `None` when
    /// it doesn't record tokens. At least that for a session that only records a sum.
    fn loaded(&self, row: &SessionRow, tokens: u64) -> Option<f64> {
        let waste = Waste {
            entered: tokens,
            carried: tokens * (row.calls()? - 1),
            rewritten: 0,
        };
        Some(weigh(&waste, &self.setting.prices.weights(main_model(row))))
    }

    /// One new line in the project's agent file. When that is an `AGENTS.md` that Claude Code
    /// doesn't load, its own file gets a line that points there. When loading `AGENTS.md` would
    /// cost more than the sessions in `seen` wasted, the line goes where they load it already.
    fn agent_line(&self, fix: Fix, heading: &str, line: String, seen: &[Seen]) -> Fix {
        let file = self.root.map(setup::instructions_file);
        let claude = self.rows.iter().any(|r| r.harness == HarnessId::Cla);
        let link = self
            .root
            .filter(|_| claude && file == Some("AGENTS.md"))
            .and_then(|root| Some((root, setup::claude_link(root)?)));
        let Some((root, (claude, link))) = link else {
            return fix.line(file, heading, line);
        };
        let text = std::fs::read_to_string(root.join("AGENTS.md")).unwrap_or_default();
        let linked = (estimate_tokens(&text) + estimate_tokens(link)) as i64;
        let both = fix.clone().line(file, heading, line.clone());
        let both = Fix {
            always_loaded: both.always_loaded + linked,
            linked,
            ..both.edit(
                claude,
                Change::Append {
                    lines: vec![link.to_owned()],
                },
            )
        };
        let (cost, more) = self.cost(&both);
        let wasted: f64 = seen.iter().map(|s| s.weighted).sum();
        if text.is_empty() || wasted > cost + more {
            return both;
        }
        let of_claude = seen.iter().filter(|s| s.row.harness == HarnessId::Cla);
        let of_claude: f64 = of_claude.map(|s| s.weighted).sum();
        let own = if of_claude * 2.0 >= wasted {
            claude
        } else {
            "AGENTS.md"
        };
        fix.line(Some(own), heading, line)
    }

    /// The sessions that hold a fact, by the session the user started.
    fn holders(&self, fact: Fact) -> Result<HashSet<(HarnessId, &'a str)>> {
        let ids = self.setting.db.holders(fact)?;
        Ok(self
            .rows
            .iter()
            .filter(|r| ids.contains(&r.id))
            .map(|r| (r.harness, r.root.as_str()))
            .collect())
    }
}

fn costliest_first(seen: &mut [Seen]) {
    seen.sort_by(|a, b| {
        b.weighted
            .total_cmp(&a.weighted)
            .then_with(|| b.ms.cmp(&a.ms))
    });
}

/// A correction or a pasted block has many subjects. Those that no other session shares say the
/// same thing again, so they are folded into the one that most sessions share. Returns them by the
/// subject they went into.
fn fold(groups: &mut Groups) -> HashMap<i64, Vec<i64>> {
    let mut folded: HashMap<i64, Vec<i64>> = HashMap::new();
    let sessions = |seen: &[Seen]| -> BTreeSet<String> {
        seen.iter()
            .map(|s| format!("{} {}", s.row.harness.code(), s.row.root))
            .collect()
    };
    for rule in RuleId::ALL.into_iter().filter(|r| r.spans_projects()) {
        let mut keys: Vec<_> = groups
            .iter()
            .filter(|((r, _), _)| *r == rule)
            .map(|(key, seen)| (sessions(seen), *key))
            .collect();
        keys.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.1.cmp(&b.1)));
        let mut kept: Vec<(BTreeSet<String>, (RuleId, i64))> = vec![];
        for (roots, key) in keys {
            let Some((_, into)) = kept.iter().find(|(k, _)| roots.is_subset(k)) else {
                kept.push((roots, key));
                continue;
            };
            folded.entry(into.1).or_default().push(key.1);
            let more = groups.remove(&key).unwrap_or_default();
            let Some(all) = groups.get_mut(into) else {
                continue;
            };
            // The parts of a block add up; the sessions stay the same.
            for s in more {
                if let Some(same) = all.iter_mut().find(|a| a.row.id == s.row.id) {
                    same.known |= s.known;
                    same.weighted += s.weighted;
                    add(&mut same.usd, s.usd);
                }
            }
        }
    }
    folded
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

fn saving(seen: &[Seen], totals: &Totals) -> Saving {
    let weighted: f64 = seen.iter().map(|s| s.weighted).sum();
    let ms: u64 = seen.iter().map(|s| s.ms).sum();
    let known = seen.iter().any(|s| s.known);
    let mut usd = None;
    for s in seen {
        add(&mut usd, s.usd);
    }
    Saving {
        tokens: known.then_some(weighted as u64),
        usd,
        ms,
        token_share: (known && totals.weighted > 0.0)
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

impl<'a> Reader<'a> {
    fn new(db: &'a Db) -> Reader<'a> {
        Reader {
            db,
            opened: HashMap::new(),
            parsed: HashMap::new(),
            read: HashMap::new(),
        }
    }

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
        label: redact(&label).into_owned(),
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
