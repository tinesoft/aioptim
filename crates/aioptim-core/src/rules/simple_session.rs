//! Oversized model: short and simple sessions. Whether their model is a costly one depends on
//! the prices, so `findings` decides that, and works out the saving.

use super::{Hit, RuleId};
use crate::model::{Event, Outcome, Session, ToolKind};

const MAX_CALLS: usize = 10;
const MAX_OUTPUT: u64 = 5_000;

pub(super) fn detect(session: &Session) -> Option<Hit> {
    if session.parent.is_some() {
        return None;
    }
    let (mut calls, mut output, mut edits) = (0, 0, 0);
    let mut model = None;
    for event in &session.events {
        match event {
            Event::Call(call) => {
                calls += 1;
                output += call.usage.map_or(0, |u| u.output);
                // A session that changed its model already chose one.
                if *model.get_or_insert(&call.model) != &call.model {
                    return None;
                }
            }
            Event::Tool(tool) => {
                edits += usize::from(tool.kind == ToolKind::Edit || !tool.changed.is_empty());
                if tool.kind == ToolKind::Subagent || tool.outcome == Outcome::Failed {
                    return None;
                }
            }
            Event::Compaction { .. } | Event::LimitReached { .. } => return None,
            // Its tokens may be of many more calls than the session shows.
            Event::Total { .. } => return None,
            Event::Prompt { .. } => {}
        }
    }
    let model = model.filter(|_| calls <= MAX_CALLS && output <= MAX_OUTPUT && edits <= 1)?;
    let s = if calls == 1 { "" } else { "s" };
    Some(Hit::new(
        RuleId::OversizedModel,
        model,
        1,
        format!("{calls} call{s}, {output} tokens written"),
    ))
}
