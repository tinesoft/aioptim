//! What a session touched and used, as hashes. A finding about something that did *not* happen
//! (a server never called, a section nobody needed) asks which sessions hold a fact, without
//! reading them again and without the database holding a name (ADR 0005).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::model::{AddOn, AddOnKind, LineRange, Outcome, Session, ToolKind};
use crate::rules::Timeline;

#[derive(Debug, Clone, Copy)]
pub(crate) enum Fact<'a> {
    /// The harness records which add-ons a session uses.
    RecordsUse,
    /// The harness records which add-ons of this kind it loaded.
    RecordsLoaded(AddOnKind),
    Loaded(&'a AddOn),
    Used(&'a AddOn),
    /// The model ran at least one tool.
    Worked,
    /// A file, or a folder of one, relative to the project.
    Touched(&'a str),
    /// A command, as `command::Line` names it.
    Ran(&'a str),
}

impl Fact<'_> {
    pub fn hash(self) -> i64 {
        let kind = |k: AddOnKind| match k {
            AddOnKind::Mcp => "mcp",
            AddOnKind::Skill => "skill",
            AddOnKind::Subagent => "subagent",
        };
        let parts = match self {
            Fact::RecordsUse => ["records use", "", ""],
            Fact::RecordsLoaded(k) => ["records loaded", kind(k), ""],
            Fact::Loaded(a) => ["loaded", kind(a.kind), &a.name],
            Fact::Used(a) => ["used", kind(a.kind), &a.name],
            Fact::Worked => ["worked", "", ""],
            Fact::Touched(path) => ["touched", path.trim_end_matches('/'), ""],
            Fact::Ran(name) => ["ran", name, ""],
        };
        crate::db::hash(&parts)
    }
}

pub(crate) fn of(session: &Session, t: &Timeline) -> BTreeSet<i64> {
    let mut out = BTreeSet::new();
    if let Some(used) = &session.used {
        out.insert(Fact::RecordsUse.hash());
        out.extend(used.iter().map(|a| Fact::Used(a).hash()));
    }
    for a in &session.loaded {
        out.insert(Fact::RecordsLoaded(a.kind).hash());
        out.insert(Fact::Loaded(a).hash());
    }
    let mut paths = BTreeSet::new();
    let mut names = BTreeSet::new();
    for (i, _) in t.tools() {
        for path in t.touched(i) {
            for folder in Path::new(path).ancestors() {
                let Some(folder) = folder.to_str().filter(|f| !f.is_empty() && *f != "/") else {
                    break;
                };
                if !paths.insert(folder) {
                    break;
                }
            }
        }
        for name in t.line(i).map_or(&[][..], |l| &l.names) {
            names.insert(name.as_str());
        }
    }
    if t.tools().next().is_some() {
        out.insert(Fact::Worked.hash());
    }
    out.extend(paths.into_iter().map(|p| Fact::Touched(p).hash()));
    out.extend(names.into_iter().map(|n| Fact::Ran(n).hash()));
    out
}

/// The files a session read whole, as hashes, and the tokens of each. A subagent that reads what
/// its parent read is only seen by comparing the two.
pub(crate) fn whole_reads(t: &Timeline) -> BTreeMap<i64, u64> {
    /// A file too small to matter, or a notice that it is unchanged.
    const MIN_TOKENS: u64 = 200;
    let mut out = BTreeMap::new();
    for (i, tool) in t.tools() {
        if tool.kind == ToolKind::Read
            && tool.outcome == Outcome::Ok
            && tool.range == LineRange::Whole
            && tool.output_tokens >= MIN_TOKENS
        {
            if let Some(file) = t.touched(i).first() {
                out.insert(Fact::Touched(file).hash(), tool.output_tokens);
            }
        }
    }
    out
}
