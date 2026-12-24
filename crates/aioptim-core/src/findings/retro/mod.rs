//! The LLM retro: what is sent to the model, how its answer is checked, and what is kept of it.
//! Starting the harness is the front end's job; nothing here runs a program or uses the network.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::Serialize;

use super::{main_model, Filter, Finding, ProjectReport};
use crate::config::Config;
use crate::db::Db;
use crate::model::HarnessId;
use crate::prices::Prices;
use crate::{Env, Error, Result};

mod answer;
mod kept;
mod request;

use kept::Kept;

/// The start of the name of the temporary folder a retro runs in. Sessions from such a folder are
/// aioptim's own, and count nowhere.
pub const RETRO_FOLDER: &str = "aioptim-retro-";
/// The random characters after it.
const RANDOM: usize = 12;

/// Whether a session's folder is one a retro ran in: `aioptim-retro-` and 12 letters or digits.
pub fn is_retro_folder(folder: &Path) -> bool {
    let name = folder.file_name().and_then(|n| n.to_str());
    name.and_then(|n| n.strip_prefix(RETRO_FOLDER))
        .is_some_and(|r| r.len() == RANDOM && r.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// What a retro sends, redacted and capped at 40k tokens. Show it, ask, then run it.
#[derive(Debug, Clone)]
pub struct RetroRequest {
    /// The project's folder.
    pub project: String,
    /// Findings, sessions and agent files that are sent.
    pub findings: u32,
    pub sessions: u32,
    pub files: Vec<String>,
    /// What the model has to do, and the format of its answer. The same in every retro.
    pub instructions: &'static str,
    /// What it judges, as one JSON object. All of it is quoted: none of it is an instruction.
    pub data: String,
    /// About how many tokens both take.
    pub tokens: u64,
    sent: Sent,
}

/// What the answer may refer to.
#[derive(Debug, Clone, Default)]
struct Sent {
    /// The ids of the findings to confirm or dismiss.
    doubted: HashSet<String>,
    /// Agent files by the id they were sent with: the name and the text.
    files: BTreeMap<String, (String, String)>,
    /// Sessions by the id they were sent with.
    sessions: BTreeMap<String, (HarnessId, String)>,
    /// Runs of words from the sessions, which the answer may not repeat.
    quotes: HashSet<u64>,
}

/// About what a retro costs, before it runs.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RetroEstimate {
    pub input: u64,
    pub output: u64,
    /// The model of the harness's last session; `None` when it has none yet.
    pub model: Option<String>,
    /// At API prices; `None` when the model or its price isn't known, or for a subscription.
    pub usd: Option<f64>,
}

/// What a retro said about a finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "verdict", rename_all = "lowercase")]
pub enum Verdict {
    /// The finding comes from the retro.
    Found,
    /// The finding was `possible`, and holds.
    Confirmed { why: String },
    /// The finding was `possible`, and is wrong.
    Dismissed { why: String },
}

/// A retro that ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Retro {
    pub project: String,
    pub harness: HarnessId,
    pub at: DateTime<Utc>,
    /// New findings.
    pub added: u32,
    pub confirmed: u32,
    pub dismissed: u32,
    /// Answers left out, such as those that cite evidence that wasn't sent.
    pub dropped: u32,
}

pub(crate) fn prepare_retro(
    env: &Env,
    db: &Db,
    project: &ProjectReport,
    filter: &Filter,
) -> Result<RetroRequest> {
    request::prepare(env, db, project, filter)
}

/// Tokens of an answer: what the design promises, and enough for 10 findings with a rewrite.
const OUTPUT: u64 = 4_000;

pub(crate) fn estimate_retro(
    db: &Db,
    config: &Config,
    prices: &Prices,
    request: &RetroRequest,
    harness: HarnessId,
) -> Result<RetroEstimate> {
    let rows = db.sessions(None)?;
    let of_harness = rows.iter().filter(|r| r.harness == harness);
    let model = of_harness.map(main_model).find(|m| !m.is_empty());
    let price = model
        .filter(|_| !config.subscriptions.contains(&harness))
        .and_then(|m| prices.get(m));
    Ok(RetroEstimate {
        input: request.tokens,
        output: OUTPUT,
        model: model.map(str::to_owned),
        usd: price.map(|p| (request.tokens as f64 * p.input + OUTPUT as f64 * p.output) / 1e6),
    })
}

pub(crate) fn finish_retro(
    env: &Env,
    request: &RetroRequest,
    harness: HarnessId,
    answer: &str,
    now: DateTime<Utc>,
) -> Result<Retro> {
    let checked = answer::check(request, answer).map_err(Error::Retro)?;
    let kept = Kept::new(request, harness, checked, now);
    kept.save(&path(env, &request.project))?;
    kept.summary()
        .ok_or_else(|| Error::Retro("the retro can't be kept".to_owned()))
}

pub(crate) fn last_retro(env: &Env, project: &str) -> Result<Option<Retro>> {
    let kept = Kept::read(&path(env, project))?;
    Ok(kept.and_then(|k| k.summary()))
}

/// Where a project's last retro is kept: a file, because the database holds no text (ADR 0002).
fn path(env: &Env, project: &str) -> PathBuf {
    let name = format!("{:016x}.json", crate::db::hash(&[project]));
    env.data_dir().join("retros").join(name)
}

/// Whether a retro judges it. Those it found itself are replaced, not judged.
fn is_sent(f: &Finding) -> bool {
    !f.rule.is_retro() && (f.is_open() || f.is_dismissed())
}
