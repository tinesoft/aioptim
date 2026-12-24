//! Checks the model's answer. It is untrusted: a session can hold text that steers the model. What
//! doesn't hold up is dropped.

use std::collections::HashSet;

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;

use super::request::runs;
use super::{RetroRequest, Sent};
use crate::findings::clip;
use crate::model::HarnessId;
use crate::redact::{redact, MARK};
use crate::rules::RuleId;

const MAX_FINDINGS: usize = 10;
const MAX_EDITS: usize = 10;
const MAX_LINES: usize = 60;
const TITLE: usize = 100;
const TEXT: usize = 500;

/// Where review rules go. It costs nothing until a review.
pub(super) const STANDARDS: &str = "CODING_STANDARDS.md";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    findings: Vec<Value>,
    verdicts: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFinding {
    rule: String,
    title: String,
    why: String,
    evidence: Vec<String>,
    fix: String,
    edits: Vec<Rewrite>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawVerdict {
    finding: String,
    verdict: Judged,
    why: String,
    evidence: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Judged {
    Confirm,
    Dismiss,
}

/// Lines to put in the place of others.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Rewrite {
    pub file: String,
    #[serde(default)]
    pub first: usize,
    /// Empty to add `new` at the end.
    pub old: Vec<String>,
    pub new: Vec<String>,
}

pub(super) struct Found {
    pub rule: RuleId,
    pub title: String,
    pub why: String,
    pub fix: String,
    pub edits: Vec<Rewrite>,
    /// The sessions it cites. Empty when it cites agent files only.
    pub sessions: Vec<(HarnessId, String)>,
}

pub(super) struct Verdict {
    pub finding: String,
    pub confirmed: bool,
    pub why: String,
}

#[derive(Default)]
pub(super) struct Checked {
    pub findings: Vec<Found>,
    pub verdicts: Vec<Verdict>,
    pub dropped: u32,
}

/// `Err` says why nothing of the answer can be used.
pub(super) fn check(request: &RetroRequest, text: &str) -> Result<Checked, String> {
    let answer = parse(text)?;
    let sent = &request.sent;
    let mut out = Checked::default();
    let mut seen = HashSet::new();
    for value in answer.findings {
        let found = read(value).and_then(|raw| finding(raw, sent));
        match found.filter(|f| out.findings.len() < MAX_FINDINGS && seen.insert(f.title.clone())) {
            Some(found) => out.findings.push(found),
            None => out.dropped += 1,
        }
    }
    for value in answer.verdicts {
        let verdict = read(value).and_then(|raw| verdict(raw, sent));
        match verdict.filter(|v| seen.insert(v.finding.clone())) {
            Some(verdict) => out.verdicts.push(verdict),
            None => out.dropped += 1,
        }
    }
    Ok(out)
}

/// The JSON object of an answer. Models like to put it in a code block, or a word before it.
fn parse(text: &str) -> Result<Answer, String> {
    let object = match (text.find('{'), text.rfind('}')) {
        (Some(from), Some(to)) if from < to => &text[from..=to],
        _ => return Err("the answer holds no JSON, so nothing was added".to_owned()),
    };
    serde_json::from_str(object).map_err(|e| {
        format!("the answer isn't in the format asked for ({e}), so nothing was added")
    })
}

fn read<T: DeserializeOwned>(value: Value) -> Option<T> {
    serde_json::from_value(value).ok()
}

fn finding(raw: RawFinding, sent: &Sent) -> Option<Found> {
    let rule = RuleId::from_name(&raw.rule).filter(|r| r.is_retro())?;
    let sessions = cited(&raw.evidence, sent)?;
    // An agent file shows what it says, not what an agent lacked or was asked.
    let of_files = matches!(rule, RuleId::NoOp | RuleId::CodingStandard);
    if sessions.is_empty() && !of_files {
        return None;
    }
    let edits = match rule {
        RuleId::VagueStart => vec![], // it is a habit
        _ => raw.edits,
    };
    if rule == RuleId::NoOp && edits.is_empty() || edits.len() > MAX_EDITS {
        return None;
    }
    if !edits.iter().all(|e| allowed(e, rule, sent)) {
        return None;
    }
    Some(Found {
        rule,
        title: said(&raw.title, TITLE, sent)?,
        why: said(&raw.why, TEXT, sent)?,
        fix: said(&raw.fix, TEXT, sent)?,
        edits,
        sessions,
    })
}

fn verdict(raw: RawVerdict, sent: &Sent) -> Option<Verdict> {
    let sessions = cited(&raw.evidence, sent)?;
    if sessions.is_empty() && !raw.evidence.iter().any(|id| sent.files.contains_key(id)) {
        return None;
    }
    sent.doubted.get(&raw.finding)?;
    Some(Verdict {
        why: said(&raw.why, TEXT, sent)?,
        confirmed: matches!(raw.verdict, Judged::Confirm),
        finding: raw.finding,
    })
}

/// The sessions among the evidence. `None` when there is no evidence, or some of it wasn't sent.
fn cited(evidence: &[String], sent: &Sent) -> Option<Vec<(HarnessId, String)>> {
    let mut out = vec![];
    for id in evidence {
        match sent.sessions.get(id) {
            Some(key) if !out.contains(key) => out.push(key.clone()),
            Some(_) => {}
            None => drop(sent.files.get(id)?),
        }
    }
    (!evidence.is_empty()).then_some(out)
}

/// What the model wrote, on one line and without secrets. `None` when there is nothing, or when it
/// copies a session: what is kept may not hold session text (ADR 0002).
fn said(text: &str, max: usize, sent: &Sent) -> Option<String> {
    if copies(text, sent) {
        return None;
    }
    let safe = redact(text);
    let words: Vec<&str> = safe
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect();
    let line = clip(&words.join(" "), max);
    (!line.is_empty()).then_some(line)
}

fn copies(text: &str, sent: &Sent) -> bool {
    runs(text).iter().any(|run| sent.quotes.contains(run))
}

/// Whether a rewrite touches only lines that were sent, and writes plain lines.
fn allowed(e: &Rewrite, rule: RuleId, sent: &Sent) -> bool {
    let plain = |l: &String| !l.chars().any(|c| c.is_control() && c != '\t') && !l.contains(MARK);
    if e.old.is_empty() && e.new.is_empty()
        || e.old.len().max(e.new.len()) > MAX_LINES
        || !e.old.iter().chain(&e.new).all(plain)
        || copies(&e.new.join("\n"), sent)
        || *redact(&e.new.join("\n")) != *e.new.join("\n")
    {
        return false;
    }
    let file = sent.files.values().find(|(name, _)| *name == e.file);
    match file {
        Some((_, text)) => e.old.is_empty() || place(text, e.first, &e.old).is_some(),
        None => rule == RuleId::CodingStandard && e.file == STANDARDS && e.old.is_empty(),
    }
}

/// The number of the line where `old` starts: `first` when it is there, else the only other place.
pub(super) fn place(text: &str, first: usize, old: &[String]) -> Option<usize> {
    let lines: Vec<&str> = text.trim_start_matches('\u{feff}').lines().collect();
    let mut found = lines
        .windows(old.len().max(1))
        .enumerate()
        .filter(|(_, l)| l.iter().eq(old.iter()))
        .map(|(n, _)| n + 1);
    let one = found.next()?;
    if one == first {
        return Some(first);
    }
    let mut more = found.peekable();
    match more.peek() {
        None => Some(one),
        Some(_) => more.find(|n| *n == first),
    }
}
