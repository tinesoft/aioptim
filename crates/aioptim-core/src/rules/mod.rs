//! The detection rules that read one session at a time.
//!
//! Each rule returns hits: what was wasted, on what, how often. Hits of the same rule on the
//! same subject in several sessions make a finding. A tool call belongs to one hit at most, in
//! the order the rules run, so totals never count it twice (ADR 0003).

use std::collections::HashSet;

use serde::Serialize;

use crate::model::{Event, Session, ToolCall};

mod big_output;
mod cache_break;
mod re_read;
mod retry_loop;
mod slow_command;

/// The group a rule belongs to, as the fixes screen filters them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    Tokens,
    Wandering,
    Steering,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuleId {
    ReRead,
    BigOutput,
    CacheBreak,
    RetryLoop,
    SlowCommand,
    StaleLine,
}

impl RuleId {
    pub const ALL: [RuleId; 6] = [
        RuleId::ReRead,
        RuleId::BigOutput,
        RuleId::CacheBreak,
        RuleId::RetryLoop,
        RuleId::SlowCommand,
        RuleId::StaleLine,
    ];

    /// `re-read`, as JSON and the database spell it.
    pub fn name(self) -> &'static str {
        match self {
            RuleId::ReRead => "re-read",
            RuleId::BigOutput => "big-output",
            RuleId::CacheBreak => "cache-break",
            RuleId::RetryLoop => "retry-loop",
            RuleId::SlowCommand => "slow-command",
            RuleId::StaleLine => "stale-line",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<RuleId> {
        RuleId::ALL.into_iter().find(|r| r.name() == name)
    }

    pub fn group(self) -> Group {
        match self {
            RuleId::ReRead | RuleId::BigOutput | RuleId::CacheBreak => Group::Tokens,
            RuleId::RetryLoop | RuleId::SlowCommand => Group::Wandering,
            RuleId::StaleLine => Group::Steering,
        }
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
    pub ms: u64,
    /// What happened, in a few words: `read 7×`.
    pub label: String,
    /// Other commands on the same line may be the cause.
    pub shared: bool,
    /// More to show, such as the error; may hold session text.
    pub detail: Option<String>,
}

/// A session with what the rules look up often.
pub(crate) struct Timeline<'a> {
    pub events: &'a [Event],
    /// For each event, how many calls follow it before the context is replaced.
    calls_after: Vec<u64>,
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
        Timeline {
            events,
            calls_after,
        }
    }

    /// The tools, with their position.
    pub fn tools(&self) -> impl Iterator<Item = (usize, &'a ToolCall)> {
        self.events.iter().enumerate().filter_map(|(i, e)| match e {
            Event::Tool(t) => Some((i, t)),
            _ => None,
        })
    }

    /// What `tokens` that entered the context at event `i` cost: once when the next call sent
    /// them, then a cache read on every call after it.
    pub fn waste(&self, i: usize, tokens: u64) -> Waste {
        match self.calls_after[i] {
            0 => Waste::default(),
            n => Waste {
                entered: tokens,
                carried: tokens * (n - 1),
                rewritten: 0,
            },
        }
    }
}

/// Every hit in a session.
pub(crate) fn detect(session: &Session) -> Vec<Hit> {
    let timeline = Timeline::new(session);
    let root = session.project.as_deref();
    let mut taken = HashSet::new();
    let mut hits = retry_loop::detect(&timeline, &mut taken);
    hits.extend(re_read::detect(&timeline, root, &mut taken));
    hits.extend(big_output::detect(&timeline, &mut taken));
    hits.extend(slow_command::detect(&timeline, &mut taken));
    hits.extend(cache_break::detect(&timeline));
    hits
}
