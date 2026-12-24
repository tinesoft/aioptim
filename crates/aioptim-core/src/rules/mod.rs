//! The detection rules that read one session at a time.
//!
//! Each rule returns hits: what was wasted, on what, how often. Hits of the same rule on the
//! same subject in several sessions make a finding. A tool call belongs to one hit at most, in
//! the order the rules run. What two hits still share is an `Overlap`, so that totals count it
//! once (ADR 0003).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use serde::Serialize;

use crate::command;
use crate::facts;
use crate::model::{Call, Event, Session, ToolCall};

mod approval_wait;
mod big_output;
mod cache_break;
mod corrections;
mod costly_subagent;
mod edit_revert;
mod empty_search;
mod late_check;
mod long_search;
mod marathon;
mod overlap;
mod re_read;
mod retry_loop;
mod serial_calls;
mod simple_session;
mod slow_command;
mod whole_read;

pub(crate) use overlap::Overlap;

/// The group a rule belongs to, as the fixes screen filters them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    Tokens,
    Wandering,
    Steering,
    Corrections,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuleId {
    ReRead,
    BigOutput,
    WholeRead,
    UnusedMcp,
    UnusedSkill,
    CacheGap,
    CacheBreak,
    Marathon,
    OversizedModel,
    CostlySubagent,
    LongSearch,
    RetryLoop,
    EditRevert,
    EmptySearch,
    SlowCommand,
    SerialCalls,
    ApprovalWait,
    Sprawl,
    Duplicate,
    CachedLookup,
    StaleLine,
    BareProhibition,
    UnreadPointer,
    NoGuardrail,
    BrokenGuardrail,
    LateCheck,
    RepeatedCorrection,
    RepeatedContext,
    // Only the retro judges these; no rule here finds them.
    NoOp,
    CodingStandard,
    MissingAccess,
    VagueStart,
}

impl RuleId {
    pub const ALL: [RuleId; 32] = [
        RuleId::ReRead,
        RuleId::BigOutput,
        RuleId::WholeRead,
        RuleId::UnusedMcp,
        RuleId::UnusedSkill,
        RuleId::CacheGap,
        RuleId::CacheBreak,
        RuleId::Marathon,
        RuleId::OversizedModel,
        RuleId::CostlySubagent,
        RuleId::LongSearch,
        RuleId::RetryLoop,
        RuleId::EditRevert,
        RuleId::EmptySearch,
        RuleId::SlowCommand,
        RuleId::SerialCalls,
        RuleId::ApprovalWait,
        RuleId::Sprawl,
        RuleId::Duplicate,
        RuleId::CachedLookup,
        RuleId::StaleLine,
        RuleId::BareProhibition,
        RuleId::UnreadPointer,
        RuleId::NoGuardrail,
        RuleId::BrokenGuardrail,
        RuleId::LateCheck,
        RuleId::RepeatedCorrection,
        RuleId::RepeatedContext,
        RuleId::NoOp,
        RuleId::CodingStandard,
        RuleId::MissingAccess,
        RuleId::VagueStart,
    ];

    /// `re-read`, as JSON and the database spell it.
    pub fn name(self) -> &'static str {
        match self {
            RuleId::ReRead => "re-read",
            RuleId::BigOutput => "big-output",
            RuleId::WholeRead => "whole-read",
            RuleId::UnusedMcp => "unused-mcp",
            RuleId::UnusedSkill => "unused-skill",
            RuleId::CacheGap => "cache-gap",
            RuleId::CacheBreak => "cache-break",
            RuleId::Marathon => "marathon",
            RuleId::OversizedModel => "oversized-model",
            RuleId::CostlySubagent => "costly-subagent",
            RuleId::LongSearch => "long-search",
            RuleId::RetryLoop => "retry-loop",
            RuleId::EditRevert => "edit-revert",
            RuleId::EmptySearch => "empty-search",
            RuleId::SlowCommand => "slow-command",
            RuleId::SerialCalls => "serial-calls",
            RuleId::ApprovalWait => "approval-wait",
            RuleId::Sprawl => "sprawl",
            RuleId::Duplicate => "duplicate",
            RuleId::CachedLookup => "cached-lookup",
            RuleId::StaleLine => "stale-line",
            RuleId::BareProhibition => "bare-prohibition",
            RuleId::UnreadPointer => "unread-pointer",
            RuleId::NoGuardrail => "no-guardrail",
            RuleId::BrokenGuardrail => "broken-guardrail",
            RuleId::LateCheck => "late-check",
            RuleId::RepeatedCorrection => "repeated-correction",
            RuleId::RepeatedContext => "repeated-context",
            RuleId::NoOp => "no-op",
            RuleId::CodingStandard => "coding-standard",
            RuleId::MissingAccess => "missing-access",
            RuleId::VagueStart => "vague-start",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<RuleId> {
        RuleId::ALL.into_iter().find(|r| r.name() == name)
    }

    pub fn group(self) -> Group {
        match self {
            RuleId::ReRead
            | RuleId::BigOutput
            | RuleId::WholeRead
            | RuleId::UnusedMcp
            | RuleId::UnusedSkill
            | RuleId::CacheGap
            | RuleId::CacheBreak
            | RuleId::Marathon
            | RuleId::OversizedModel
            | RuleId::CostlySubagent => Group::Tokens,
            RuleId::LongSearch
            | RuleId::RetryLoop
            | RuleId::EditRevert
            | RuleId::EmptySearch
            | RuleId::SlowCommand
            | RuleId::SerialCalls
            | RuleId::ApprovalWait
            | RuleId::MissingAccess
            | RuleId::VagueStart => Group::Wandering,
            RuleId::Sprawl
            | RuleId::Duplicate
            | RuleId::CachedLookup
            | RuleId::StaleLine
            | RuleId::BareProhibition
            | RuleId::UnreadPointer
            | RuleId::NoGuardrail
            | RuleId::BrokenGuardrail
            | RuleId::LateCheck
            | RuleId::NoOp
            | RuleId::CodingStandard => Group::Steering,
            RuleId::RepeatedCorrection | RuleId::RepeatedContext => Group::Corrections,
        }
    }

    /// How many sessions must show it at least, whatever the settings say.
    pub(crate) fn min_sessions(self) -> u32 {
        match self {
            RuleId::ApprovalWait | RuleId::OversizedModel => 5,
            RuleId::RepeatedContext => 3,
            RuleId::LongSearch | RuleId::RepeatedCorrection => 2,
            _ => 1,
        }
    }

    /// Whether one costly session is enough. Not for a rule about what sessions have in common.
    pub(crate) fn shows_alone(self) -> bool {
        self.min_sessions() == 1
    }

    /// Whether it reads the setup, not what a session did: such a problem has no hits.
    pub(crate) fn reads_setup(self) -> bool {
        matches!(
            self,
            RuleId::UnusedMcp
                | RuleId::UnusedSkill
                | RuleId::Sprawl
                | RuleId::Duplicate
                | RuleId::CachedLookup
                | RuleId::StaleLine
                | RuleId::BareProhibition
                | RuleId::UnreadPointer
                | RuleId::NoGuardrail
                | RuleId::BrokenGuardrail
        )
    }

    /// Whether only the retro finds it. No rule counts it, so its fix can't be measured.
    pub fn is_retro(self) -> bool {
        matches!(
            self,
            RuleId::NoOp | RuleId::CodingStandard | RuleId::MissingAccess | RuleId::VagueStart
        )
    }

    /// Whether the same subject is the same problem in every project, so the fix can belong to
    /// the user's own setup.
    pub(crate) fn spans_projects(self) -> bool {
        matches!(self, RuleId::RepeatedCorrection | RuleId::RepeatedContext)
    }
}

/// The tokens a hit wasted, by how they were billed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Waste {
    /// Entered the context once.
    pub entered: u64,
    /// Read from the cache again on each later call: tokens times calls.
    pub carried: u64,
    /// Written to the cache again when a read would have done.
    pub rewritten: u64,
}

impl Waste {
    pub fn add(&mut self, o: Waste) {
        self.entered += o.entered;
        self.carried += o.carried;
        self.rewritten += o.rewritten;
    }
}

/// One rule firing on one subject in one session.
#[derive(Debug, Clone)]
pub(crate) struct Hit {
    pub rule: RuleId,
    /// What it is about, the same in every session: a file, a command.
    pub subject: String,
    /// How often it happened in the session.
    pub count: u64,
    pub waste: Waste,
    /// The part of `waste` that is text in the context: the event it came with, and its tokens.
    text: Vec<(usize, u64)>,
    /// The part of `waste` that is context sent with a call: the call's event, and the tokens.
    context: Vec<(usize, u64)>,
    pub ms: u64,
    /// What happened, in a few words: `read 7×`.
    pub label: String,
    /// Other commands on the same line may be the cause.
    pub shared: bool,
    /// More to show, such as the error; may hold session text.
    pub detail: Option<String>,
}

impl Hit {
    fn new(rule: RuleId, subject: impl Into<String>, count: usize, label: String) -> Hit {
        Hit {
            rule,
            subject: subject.into(),
            count: count as u64,
            waste: Waste::default(),
            text: vec![],
            context: vec![],
            ms: 0,
            label,
            shared: false,
            detail: None,
        }
    }
}

/// A session with what the rules look up often.
pub(crate) struct Timeline<'a> {
    pub events: &'a [Event],
    /// For each event, how many calls follow it before the context is replaced.
    calls_after: Vec<u64>,
    /// For each event, how many calls are before it.
    calls_before: Vec<usize>,
    /// The shell lines, by the position of their tool.
    lines: HashMap<usize, command::Line>,
    /// The files each tool names, relative to the project; those outside it are left out.
    touched: HashMap<usize, Vec<String>>,
}

/// `path` relative to the project, also from one of its worktrees. `None` outside the project.
pub(crate) fn in_project(root: Option<&Path>, path: &Path) -> Option<String> {
    let path = match root.and_then(|r| path.strip_prefix(r).ok()) {
        Some(inside) => inside,
        None if path.is_absolute() => return None,
        None => path,
    };
    let path = match path.strip_prefix(".claude/worktrees") {
        Ok(rest) => rest.strip_prefix(rest.components().next()?).ok()?,
        Err(_) => path,
    };
    Some(path.to_string_lossy().replace('\\', "/")).filter(|p| !p.is_empty())
}

impl<'a> Timeline<'a> {
    pub fn new(session: &'a Session) -> Self {
        let events = session.events.as_slice();
        let mut calls_after = vec![0; events.len()];
        let mut calls = 0;
        for (i, event) in events.iter().enumerate().rev() {
            calls_after[i] = calls;
            match event {
                Event::Call(_) => calls += 1,
                Event::Compaction { .. } => calls = 0,
                _ => {}
            }
        }
        let calls_before = events
            .iter()
            .scan(0, |calls, event| {
                let before = *calls;
                *calls += usize::from(matches!(event, Event::Call(_)));
                Some(before)
            })
            .collect();
        let root = session.project.as_deref();
        let mut lines = HashMap::new();
        let mut touched = HashMap::new();
        for (i, event) in events.iter().enumerate() {
            let Event::Tool(tool) = event else { continue };
            let line = tool.command.as_deref().map(command::Line::read);
            let named = line.iter().flat_map(|l| &l.paths).map(Path::new);
            let files: Vec<String> = tool
                .file
                .iter()
                .chain(&tool.changed)
                .map(|p| p.as_path())
                .chain(named)
                .filter_map(|p| in_project(root, p))
                .collect();
            touched.insert(i, files);
            if let Some(line) = line {
                lines.insert(i, line);
            }
        }
        Timeline {
            events,
            calls_after,
            calls_before,
            lines,
            touched,
        }
    }

    pub fn line(&self, i: usize) -> Option<&command::Line> {
        self.lines.get(&i)
    }

    /// The files and folders the tool at `i` names.
    pub fn touched(&self, i: usize) -> &[String] {
        self.touched.get(&i).map_or(&[], Vec::as_slice)
    }

    /// The call that asked for the tool at `i`, and whether it asked for nothing else.
    pub fn asked_by(&self, i: usize) -> Option<(usize, &'a Call, bool)> {
        let at = self.events[..i]
            .iter()
            .rposition(|e| !matches!(e, Event::Tool(_)))?;
        let Event::Call(call) = &self.events[at] else {
            return None;
        };
        let alone = at + 1 == i && !matches!(self.events.get(i + 1), Some(Event::Tool(_)));
        Some((at, call, alone))
    }

    /// The tools, with their position.
    pub fn tools(&self) -> impl Iterator<Item = (usize, &'a ToolCall)> {
        self.events.iter().enumerate().filter_map(|(i, e)| match e {
            Event::Tool(t) => Some((i, t)),
            _ => None,
        })
    }

    /// How many calls sent what entered the context at event `i`.
    fn sent(&self, i: usize) -> u64 {
        let mut calls = self.calls_after[i];
        let pruned = match &self.events[i] {
            Event::Tool(tool) => tool.pruned,
            _ => None,
        };
        if let Some(at) = pruned {
            // The harness stopped sending it then.
            let sent = |e: &&Event| matches!(e, Event::Call(c) if c.ts.is_none_or(|ts| ts < at));
            calls = calls.min(self.events[i..].iter().filter(sent).count() as u64);
        }
        calls
    }

    /// What `tokens` that entered the context at event `i` cost: once when the next call sent
    /// them, then a cache read on every call after it.
    fn waste(&self, i: usize, tokens: u64) -> Waste {
        match self.sent(i) {
            0 => Waste::default(),
            n => Waste {
                entered: tokens,
                carried: tokens * (n - 1),
                rewritten: 0,
            },
        }
    }
}

/// What the database keeps of a session, besides its totals.
#[derive(Debug, Default)]
pub(crate) struct Found {
    pub hits: Vec<Hit>,
    pub overlaps: Vec<Overlap>,
    pub facts: BTreeSet<i64>,
    /// Files read whole, and their tokens.
    pub reads: BTreeMap<i64, u64>,
}

impl Found {
    pub fn read(session: &Session) -> Found {
        let timeline = Timeline::new(session);
        let hits = hits(session, &timeline);
        Found {
            overlaps: overlap::of(&timeline, &hits),
            hits,
            facts: facts::of(session, &timeline),
            reads: facts::whole_reads(&timeline),
        }
    }
}

/// Every hit in a session.
pub(crate) fn detect(session: &Session) -> Vec<Hit> {
    hits(session, &Timeline::new(session))
}

fn hits(session: &Session, timeline: &Timeline) -> Vec<Hit> {
    let root = session.project.as_deref();
    let mut taken = HashSet::new();
    let mut hits = retry_loop::detect(timeline, &mut taken);
    hits.extend(re_read::detect(timeline, root, &mut taken));
    hits.extend(whole_read::detect(timeline, &mut taken));
    hits.extend(big_output::detect(timeline, &mut taken));
    hits.extend(slow_command::detect(timeline, &mut taken));
    hits.extend(late_check::detect(timeline, &mut taken));
    hits.extend(edit_revert::detect(timeline, &mut taken));
    hits.extend(empty_search::detect(timeline, &mut taken));
    hits.extend(long_search::detect(timeline, &mut taken));
    // These count calls to the model or the user's words, not what a tool returned. `overlap`
    // works out what they share with the ones above.
    hits.extend(serial_calls::detect(timeline));
    hits.extend(cache_break::detect(timeline));
    hits.extend(marathon::detect(timeline));
    hits.extend(approval_wait::detect(timeline));
    hits.extend(costly_subagent::detect(session, timeline));
    hits.extend(simple_session::detect(session));
    hits.extend(corrections::detect(timeline));
    for hit in &mut hits {
        for &(i, tokens) in &hit.text {
            hit.waste.add(timeline.waste(i, tokens));
        }
        hit.waste.carried += hit.context.iter().map(|(_, tokens)| tokens).sum::<u64>();
    }
    hits
}
