//! The session model shared by the adapters, the database and the rules.

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::Serialize;

/// How much a harness's sessions let aioptim find.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    /// Every finding, with token and time savings.
    Full,
    /// Token savings, with gaps where a field isn't recorded.
    Tokens,
    /// No token savings.
    Behaviour,
}

impl Tier {
    pub fn name(self) -> &'static str {
        match self {
            Tier::Full => "full",
            Tier::Tokens => "tokens",
            Tier::Behaviour => "behaviour",
        }
    }
}

/// Static facts about one harness.
#[derive(Debug)]
pub struct HarnessInfo {
    pub id: HarnessId,
    pub code: &'static str,
    pub name: &'static str,
    pub tier: Tier,
    /// What its sessions record, in a few words.
    pub records: &'static str,
}

macro_rules! harnesses {
    ($($id:ident $code:literal $name:literal $tier:ident $records:literal,)*) => {
        /// A harness, identified by its fixed 3-letter code (the same as in aigrep).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
        #[serde(rename_all = "lowercase")]
        pub enum HarnessId { $($id,)* }

        static HARNESSES: &[HarnessInfo] = &[
            $(HarnessInfo {
                id: HarnessId::$id,
                code: $code,
                name: $name,
                tier: Tier::$tier,
                records: $records,
            },)*
        ];
    };
}

harnesses! {
    Cla "cla" "Claude Code" Full "tokens · cache · errors · timing",
    Cdx "cdx" "Codex CLI" Full "tokens · cache · errors · timing",
    Opc "opc" "opencode" Full "tokens · cache · errors · timing",
    Kil "kil" "Kilo Code" Tokens "tokens · errors",
    Qwn "qwn" "Qwen Code" Tokens "tokens · errors",
    Gse "gse" "goose" Tokens "tokens · errors",
    Fdr "fdr" "Factory Droid" Tokens "tokens per session · errors",
    Cln "cln" "Cline" Tokens "tokens · errors",
    Cnt "cnt" "Continue" Tokens "tokens (CLI only) · no message times",
    Cur "cur" "Cursor" Tokens "tokens (older editors only) · errors",
    Cpv "cpv" "Copilot VS Code" Tokens "tokens · timing · exit codes",
    Cpc "cpc" "Copilot CLI" Tokens "tokens · cache · errors · timing",
    Grk "grk" "Grok Build" Tokens "tokens per turn · errors · timing",
    Vib "vib" "Vibe" Tokens "tokens per session · errors · tool timing",
    Kir "kir" "Kiro" Behaviour "tool calls · errors",
    Agy "agy" "Antigravity" Tokens "tokens · cache · errors · timing",
    Zed "zed" "Zed" Tokens "tokens per session · errors",
    Dvn "dvn" "Devin" Tokens "tokens · cache · timing · no exit codes",
    Aid "aid" "Aider" Tokens "tokens (rounded) · edits · no message times",
}

impl HarnessId {
    /// Every harness, in the order Sources lists them.
    pub fn all() -> &'static [HarnessInfo] {
        HARNESSES
    }

    pub fn info(self) -> &'static HarnessInfo {
        &HARNESSES[self as usize]
    }

    pub fn code(self) -> &'static str {
        self.info().code
    }

    pub fn from_code(code: &str) -> Option<HarnessId> {
        HARNESSES.iter().find(|h| h.code == code).map(|h| h.id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct SessionKey {
    pub harness: HarnessId,
    pub id: String,
}

/// One conversation with a harness, as an adapter read it from one store file.
#[derive(Debug, Clone)]
pub struct Session {
    pub key: SessionKey,
    /// `None` when the store records no project.
    pub project: Option<PathBuf>,
    pub title: Option<String>,
    pub started: DateTime<Utc>,
    pub updated: DateTime<Utc>,
    /// The session that started this one, for a subagent session.
    pub parent: Option<SessionKey>,
    /// For a subagent session, the kind of subagent, as the harness names it.
    pub subagent: Option<String>,
    /// For a subagent session, the size of the answer its parent got.
    pub returned_tokens: Option<u64>,
    /// The add-ons the harness offered the model. Empty when it doesn't record them.
    pub loaded: Vec<AddOn>,
    /// The add-ons the model or the user used. `None` when the harness doesn't record it:
    /// without that, "never used" can't be told from "not known".
    pub used: Option<Vec<AddOn>>,
    pub events: Vec<Event>,
}

impl Session {
    /// Whether it holds a request to the model: without one there is nothing to measure.
    pub fn has_calls(&self) -> bool {
        self.events.iter().any(|e| matches!(e, Event::Call(_)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AddOnKind {
    Mcp,
    /// A skill or a custom command.
    Skill,
    Subagent,
}

/// Something the user adds to a harness, by the name its config gives it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AddOn {
    pub kind: AddOnKind,
    pub name: String,
}

impl AddOn {
    pub fn new(kind: AddOnKind, name: &str) -> AddOn {
        // Tool names spell a server without its spaces and dots: `mcp__claude_ai_Docs__read`.
        let name = match kind {
            AddOnKind::Mcp => name
                .chars()
                .map(|c| match c {
                    'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '-' => c,
                    _ => '_',
                })
                .collect(),
            _ => name.to_owned(),
        };
        AddOn { kind, name }
    }

    /// The server of an MCP tool named `mcp__server__tool`.
    pub fn server_of(tool: &str) -> Option<AddOn> {
        let (server, _) = tool.strip_prefix("mcp__")?.split_once("__")?;
        Some(AddOn::new(AddOnKind::Mcp, server))
    }
}

/// What happened in a session, in order.
#[derive(Debug, Clone)]
pub enum Event {
    /// The user wrote something.
    Prompt {
        ts: Option<DateTime<Utc>>,
        /// The user's own words, whole. `None` when another agent or the harness wrote them, as
        /// in a subagent session, or when they aren't recorded.
        text: Option<String>,
    },
    /// One request to the model.
    Call(Call),
    /// One tool the model ran, with its result. It comes after the call that asked for it.
    Tool(ToolCall),
    /// The harness replaced the context with a summary.
    Compaction { ts: Option<DateTime<Utc>> },
    /// The provider refused a call because a usage limit was reached.
    LimitReached { ts: Option<DateTime<Utc>> },
    /// Tokens the harness recorded without saying which calls used them, such as one sum for the
    /// session. They count in what the session cost, and no rule reads them.
    Total { model: String, usage: Usage },
}

impl Event {
    /// When the event ended.
    pub fn ts(&self) -> Option<DateTime<Utc>> {
        match self {
            Event::Prompt { ts, .. } | Event::Compaction { ts } | Event::LimitReached { ts } => *ts,
            Event::Call(c) => c.ts,
            Event::Tool(t) => t.ended.or(t.started),
            Event::Total { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Call {
    /// The provider's id for the response; a copied session repeats it.
    pub id: Option<String>,
    pub ts: Option<DateTime<Utc>>,
    pub model: String,
    pub usage: Option<Usage>,
}

/// The tokens of one call, as billed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    /// Fresh input, outside the cache.
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    /// Written to the short-lived cache.
    pub cache_write: u64,
    /// Written to the one-hour cache.
    pub cache_write_1h: u64,
}

impl Usage {
    /// Everything sent to the model.
    pub fn context(&self) -> u64 {
        self.input + self.cache_read + self.cache_write + self.cache_write_1h
    }

    pub fn add(&mut self, o: Usage) {
        self.input += o.input;
        self.output += o.output;
        self.cache_read += o.cache_read;
        self.cache_write += o.cache_write;
        self.cache_write_1h += o.cache_write_1h;
    }

    /// Field by field: a harness can record one call several times while it streams.
    pub fn max(self, o: Usage) -> Usage {
        Usage {
            input: self.input.max(o.input),
            output: self.output.max(o.output),
            cache_read: self.cache_read.max(o.cache_read),
            cache_write: self.cache_write.max(o.cache_write),
            cache_write_1h: self.cache_write_1h.max(o.cache_write_1h),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ToolKind {
    Read,
    Search,
    Edit,
    Shell,
    Mcp,
    Subagent,
    #[default]
    Other,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    Failed,
    /// The user or the harness refused it, or the user stopped it.
    Rejected,
    /// No result was recorded.
    #[default]
    Unknown,
}

/// The lines a read covered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LineRange {
    #[default]
    Whole,
    /// First and last line, from 1.
    Lines(u64, u64),
}

impl LineRange {
    pub fn covers(self, other: LineRange) -> bool {
        match (self, other) {
            (LineRange::Whole, _) => true,
            (LineRange::Lines(..), LineRange::Whole) => false,
            (LineRange::Lines(a, b), LineRange::Lines(c, d)) => a <= c && d <= b,
        }
    }
}

/// What an edit replaced, as hashes, so an edit that undoes another can be recognised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Replaced {
    pub before: u64,
    pub after: u64,
}

impl Replaced {
    /// Give the text that was replaced and the new one: of the hunk, or of the whole file when
    /// the tool writes it whole.
    pub fn new(before: &str, after: &str) -> Replaced {
        let hash = |text: &str| {
            let mut first = [0; 8];
            first.copy_from_slice(&blake3::hash(text.trim().as_bytes()).as_bytes()[..8]);
            u64::from_le_bytes(first)
        };
        Replaced {
            before: hash(before),
            after: hash(after),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ToolCall {
    pub name: String,
    pub kind: ToolKind,
    /// The file it read or changed.
    pub file: Option<PathBuf>,
    /// For a read.
    pub range: LineRange,
    /// For a read: how many lines the file has, not how many were read.
    pub total_lines: Option<u64>,
    /// For an edit: each text it replaced. Empty when the harness doesn't record both sides.
    pub replaced: Vec<Replaced>,
    /// A search that ran and found nothing.
    pub found_nothing: bool,
    /// For a shell tool.
    pub command: Option<String>,
    /// Files a shell command changed, where the harness records them.
    pub changed: Vec<PathBuf>,
    /// It ran on while the model continued, so its duration means nothing.
    pub background: bool,
    /// The size of the result the model saw, estimated from its text.
    pub output_tokens: u64,
    pub outcome: Outcome,
    /// The text of a failed result.
    pub error: Option<String>,
    /// When it ran; when the model asked for it, if that is all the harness records.
    pub started: Option<DateTime<Utc>>,
    pub ended: Option<DateTime<Utc>>,
    /// When the harness dropped its result from the context, to make room.
    pub pruned: Option<DateTime<Utc>>,
    /// How long it waited for the user's permission, without the time other tools of the same
    /// response took. `None` when the harness doesn't record when a tool started.
    pub waited_ms: Option<u64>,
}

impl ToolCall {
    /// A tool the model asked for, before anything else is known about it.
    pub fn new(name: impl Into<String>, kind: ToolKind) -> Self {
        ToolCall {
            name: name.into(),
            kind,
            ..ToolCall::default()
        }
    }

    pub fn duration_ms(&self) -> u64 {
        match (self.background, self.started, self.ended) {
            (false, Some(a), Some(b)) => (b - a).num_milliseconds().max(0) as u64,
            _ => 0,
        }
    }
}

/// About how many tokens a text takes. Harnesses don't record the size of each tool result, so
/// this is an estimate: 2.4 characters each. Measured on Claude Code sessions, where the context
/// of the next call shows what one result added (median 2.3, from 1.9 to 2.8).
pub(crate) fn estimate_tokens(text: &str) -> u64 {
    (text.chars().count() * 5).div_ceil(12) as u64
}
