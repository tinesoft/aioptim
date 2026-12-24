//! Costly subagent: one that only searches and reads takes in 20 times more than it returns. What it
//! repeats of its parent's reads needs both sessions, so `findings` compares those.

use super::{Hit, RuleId, Timeline, Waste};
use crate::model::{Event, Session, ToolKind};

const RATIO: u64 = 20;
/// Below this, a subagent costs little whatever it returns.
const MIN_READ: u64 = 50_000;

pub(super) fn detect(session: &Session, t: &Timeline) -> Option<Hit> {
    session.parent.as_ref()?;
    let returned = session.returned_tokens.filter(|r| *r > 0)?;
    // One that edits, builds or tests returns little because its work is elsewhere.
    let works = t.tools().any(|(i, tool)| match tool.kind {
        ToolKind::Edit => true,
        // Its task is to make a long page short.
        ToolKind::Other => tool.name.to_lowercase().contains("web"),
        ToolKind::Shell => !tool.changed.is_empty() || t.line(i).is_none_or(|l| l.look.is_none()),
        _ => false,
    });
    if works {
        return None;
    }
    let mut calls = session.events.iter().filter_map(|e| match e {
        Event::Call(c) => c.usage,
        _ => None,
    });
    // The first call holds the harness's own instructions. After it, only what is new counts.
    calls.next()?;
    let read: u64 = calls
        .map(|u| u.input + u.cache_write + u.cache_write_1h + u.output)
        .sum();
    if read < MIN_READ || read <= RATIO * returned {
        return None;
    }
    Some(Hit {
        waste: Waste {
            entered: read - RATIO * returned,
            ..Waste::default()
        },
        ..Hit::new(
            RuleId::CostlySubagent,
            session.subagent.as_deref().unwrap_or("subagent"),
            1,
            format!("{}k tokens for {returned} returned", read / 1000),
        )
    })
}
