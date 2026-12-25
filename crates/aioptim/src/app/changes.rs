//! Applying a fix and undoing it: a preview, a yes, then the change. The core refuses to write
//! when a file isn't as the preview showed it.

use aioptim_core::{AppliedFix, Error, Finding, FixKind, Preview, Result};

use super::{Act, App, Change, Modal, Tone, View};

/// What `a` or `u` does to a fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FixAction {
    Apply,
    /// A habit has nothing to write.
    MarkDone,
    Undo,
}

impl FixAction {
    /// `None` when the retro dismissed the finding, or aioptim can't write its fix.
    pub(crate) fn of(f: &Finding) -> Option<FixAction> {
        if f.is_applied() {
            Some(FixAction::Undo)
        } else if f.is_dismissed() {
            None
        } else if f.fix.kind == FixKind::Habit {
            Some(FixAction::MarkDone)
        } else {
            (!f.fix.edits.is_empty()).then_some(FixAction::Apply)
        }
    }
}

impl App {
    pub(super) fn act(&mut self, act: Act) {
        self.busy = true;
        self.worker.act(act);
    }

    /// `a`: shows what the fix would write. A habit has nothing to write, so it is only marked.
    pub(super) fn apply(&mut self) {
        let Some(f) = self.selected_fix().filter(|_| !self.busy) else {
            return;
        };
        let f = Box::new(f.clone());
        match FixAction::of(&f) {
            Some(FixAction::Apply) => self.act(Act::Preview(f)),
            Some(FixAction::MarkDone) => self.act(Act::MarkDone(f, self.now())),
            Some(FixAction::Undo) => self.say("already applied · u to undo", Tone::Info),
            None if f.is_dismissed() => {
                self.say("dismissed by the retro · nothing to apply", Tone::Info);
            }
            None => {
                let text = "aioptim can't write this one · c copies it as a task";
                self.say(text, Tone::Info);
            }
        }
    }

    /// `u`: shows what undoing the selected fix would write.
    pub(super) fn undo(&mut self) {
        let applied = match self.view {
            View::Results => self.applied.get(self.result),
            _ => self.selected_fix().and_then(|f| f.applied.as_ref()),
        };
        match applied.map(|a| a.id.clone()) {
            _ if self.busy => {}
            Some(id) => self.act(Act::PreviewUndo(id)),
            None if self.view == View::Results => {}
            None => self.say("not applied yet", Tone::Info),
        }
    }

    pub(super) fn ask_about(&mut self, change: Change) {
        // The user went on to something else while it was read.
        let here = matches!(self.view, View::Fixes | View::Finding | View::Results);
        if here && self.modal.is_none() {
            self.change = Some(change);
            self.diff_top.set(0);
            self.modal = Some(Modal::Change);
        }
    }

    /// The yes.
    pub(super) fn confirm(&mut self) {
        if self.busy {
            return;
        }
        self.modal = None;
        match self.change.take() {
            Some(Change::Apply(preview)) => self.act(Act::Apply(preview, self.now())),
            Some(Change::Undo(preview)) => self.act(Act::Undo(preview)),
            None => {}
        }
    }

    pub(super) fn previewed(&mut self, f: &Finding, result: Result<Preview>) {
        self.busy = false;
        match result {
            Ok(preview) => {
                self.changed = None;
                if self.selected_fix().is_some_and(|now| now.id == f.id) {
                    self.ask_about(Change::Apply(preview));
                }
            }
            // The findings are from before the file changed.
            Err(Error::Changed(file)) if self.changed.as_ref() != Some(&f.id) => {
                self.say(format!("{file} has changed · reading it again"), Tone::Info);
                self.look_again(f.id.clone());
            }
            Err(e) => {
                self.changed = None;
                self.say(e.to_string(), Tone::Warn);
            }
        }
    }

    /// Gets the findings again, then previews this one with the files as they are now.
    fn look_again(&mut self, id: String) {
        self.changed = Some(id.clone());
        self.again = Some(id);
        self.load();
    }

    pub(super) fn was_applied(&mut self, result: Result<AppliedFix>) {
        self.busy = false;
        match result {
            Ok(fix) => {
                self.changed = None;
                let text = match fix.files.as_slice() {
                    [] => "marked as done · we will compare the next sessions".to_owned(),
                    [file] => format!("applied to {file} · u to undo"),
                    files => format!("applied to {} files · u to undo", files.len()),
                };
                self.say(text, Tone::Good);
                self.set_applied(fix);
                self.load();
            }
            Err(Error::Changed(file)) => {
                let text =
                    format!("{file} has changed, nothing was written · here is the new diff");
                self.say(text, Tone::Warn);
                if let Some(id) = self.selected_fix().map(|f| f.id.clone()) {
                    self.look_again(id);
                }
            }
            Err(e) => self.say(format!("nothing was written · {e}"), Tone::Warn),
        }
    }

    pub(super) fn was_undone(&mut self, result: Result<()>) {
        self.busy = false;
        match result {
            Ok(()) => {
                self.say("undone", Tone::Good);
                self.load();
            }
            Err(e @ Error::Changed(_)) => self.say(format!("{e} · press u again"), Tone::Warn),
            Err(e) => self.say(format!("not undone · {e}"), Tone::Warn),
        }
    }

    /// Shows a fix as applied until the new findings are in, and keeps it selected.
    fn set_applied(&mut self, fix: AppliedFix) {
        let selected = self.selected_fix().map(|f| f.id.clone());
        if let Some(report) = &mut self.report {
            let all = report.projects.iter_mut().chain(&mut report.global);
            if let Some(f) = all
                .flat_map(|p| &mut p.findings)
                .find(|f| f.id == fix.finding)
            {
                f.applied = Some(fix);
            }
        }
        let at = self
            .list()
            .iter()
            .position(|f| Some(&f.id) == selected.as_ref());
        self.fix = at.unwrap_or(0);
    }
}
