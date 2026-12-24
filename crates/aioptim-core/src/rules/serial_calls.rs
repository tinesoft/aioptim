//! Serial calls: 4 or more files are read one by one, each with its own call to the model. A read
//! that follows a search depends on what it found, so only reads in a row count.

use std::collections::HashSet;

use super::{Hit, RuleId, Timeline, Waste};
use crate::command::Look;
use crate::model::{Event, Outcome, ToolKind};

const MIN_RUN: usize = 4;

pub(super) const SUBJECT: &str = "reads";

/// The files read by the only tool of a response; `None` when it does anything else.
fn reads<'a>(t: &'a Timeline, i: usize) -> Option<&'a [String]> {
    let Event::Tool(tool) = &t.events[i] else {
        return None;
    };
    let shows = match tool.kind {
        ToolKind::Read => true,
        ToolKind::Shell => t.line(i).is_some_and(|l| l.look == Some(Look::Show)),
        _ => false,
    };
    let (_, _, alone) = t.asked_by(i)?;
    (shows && alone && tool.outcome == Outcome::Ok)
        .then(|| t.touched(i))
        .filter(|files| !files.is_empty())
}

pub(super) fn detect(t: &Timeline) -> Option<Hit> {
    let (mut calls, mut longest) = (0, 0);
    let mut waste = Waste::default();
    let mut run: Vec<usize> = vec![];
    let mut files: HashSet<&str> = HashSet::new();
    let mut finish = |run: &mut Vec<usize>| {
        if run.len() >= MIN_RUN {
            longest = longest.max(run.len());
            calls += run.len() - 1;
            // One response could have asked for all of them.
            for &i in &run[1..] {
                if let Some((_, call, _)) = t.asked_by(i) {
                    waste.carried += call.usage.map_or(0, |u| u.context());
                }
            }
        }
        run.clear();
    };
    for (i, event) in t.events.iter().enumerate() {
        match event {
            Event::Call(_) => {}
            Event::Tool(_) => match reads(t, i) {
                // Another part of the same file may depend on the part before it.
                Some(new) if new.iter().all(|f| !files.contains(f.as_str())) => {
                    run.push(i);
                    files.extend(new.iter().map(String::as_str));
                }
                again => {
                    finish(&mut run);
                    files.clear();
                    if let Some(new) = again {
                        run.push(i);
                        files.extend(new.iter().map(String::as_str));
                    }
                }
            },
            _ => {
                finish(&mut run);
                files.clear();
            }
        }
    }
    finish(&mut run);
    (calls > 0).then(|| Hit {
        waste,
        ..Hit::new(
            RuleId::SerialCalls,
            SUBJECT,
            calls,
            format!("{longest} reads in a row"),
        )
    })
}
