//! `r` and `x`: the dialogs that run a retro and write a report.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use aioptim_core::{HarnessId, ProjectReport, Retro, RetroEstimate, RetroRequest};

use super::{App, Modal, Pane, Tone, View};
use crate::report::{self, Contents, Format};
use crate::runner;
use crate::text::plural;

/// What the retro dialog asks about.
pub(crate) struct Asked {
    /// The project's path.
    pub project: String,
    /// The harnesses that can run it here, and the one picked.
    pub runners: Vec<HarnessId>,
    pub runner: usize,
    /// What would be sent, and the estimate for each runner. `None` until it is collected.
    pub ready: Option<(RetroRequest, Vec<RetroEstimate>)>,
    running: Option<Running>,
}

struct Running {
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl Asked {
    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    pub fn harness(&self) -> HarnessId {
        self.runners[self.runner]
    }
}

impl App {
    /// `r`: collects what a retro of the selected project would send, and asks.
    pub(super) fn ask_retro(&mut self) {
        let Some(project) = self.retro_project().cloned() else {
            return self.say("a retro is about one project · pick one first", Tone::Info);
        };
        let runners = runner::installed(&self.env);
        if runners.is_empty() {
            let text = "a retro needs Claude Code, Codex CLI or opencode on the PATH";
            return self.say(text, Tone::Info);
        }
        let usual = self.config.retro_with;
        let runner = runners.iter().position(|h| Some(*h) == usual);
        self.worker
            .prepare_retro(project.clone(), self.filter(), runners.clone());
        self.retro = Some(Asked {
            project: project.path,
            runner: runner.unwrap_or(0),
            runners,
            ready: None,
            running: None,
        });
        self.modal = Some(Modal::Retro);
    }

    /// The project selected, unless it is the global setup, which has no retro.
    pub(super) fn retro_project(&self) -> Option<&ProjectReport> {
        self.selected_project()
            .filter(|_| !self.is_global(self.project))
    }

    pub(super) fn retro_ready(
        &mut self,
        project: &str,
        result: Result<(RetroRequest, Vec<RetroEstimate>), String>,
    ) {
        // The dialog was closed, or asks about another project by now.
        let asked = self.retro.as_mut().filter(|a| a.project == project);
        let Some(asked) = asked else { return };
        match result {
            Ok(ready) => asked.ready = Some(ready),
            Err(why) => {
                self.close_retro();
                self.say(why, Tone::Warn);
            }
        }
    }

    pub(super) fn pick_runner(&mut self, at: usize) {
        let asked = self.retro.as_mut().filter(|a| !a.running());
        if let Some(asked) = asked.filter(|a| at < a.runners.len()) {
            asked.runner = at;
        }
    }

    pub(super) fn next_runner(&mut self, forward: bool) {
        if let Some(asked) = &self.retro {
            let n = asked.runners.len();
            let step = if forward { 1 } else { n - 1 };
            self.pick_runner((asked.runner + step) % n);
        }
    }

    /// The yes: from here on, the excerpts leave the machine.
    pub(super) fn run_retro(&mut self) {
        let now = self.now();
        let Some(asked) = self.retro.as_mut().filter(|a| !a.running()) else {
            return;
        };
        let Some((request, estimates)) = &asked.ready else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let model = estimates[asked.runner].model.clone();
        let run = (request.clone(), asked.harness(), model, now);
        let thread = self.worker.run_retro(run, cancel.clone());
        asked.running = Some(Running { cancel, thread });
    }

    /// Closes the dialog, and stops the retro that runs.
    pub(super) fn close_retro(&mut self) {
        self.modal = None;
        if let Some(running) = self.retro.take().and_then(|a| a.running) {
            running.cancel.store(true, Ordering::Relaxed);
            // It looks 20 times a second. Without the wait, quitting would leave the harness running.
            let _ = running.thread.join();
            self.say("retro stopped · nothing was added", Tone::Info);
        }
    }

    pub(super) fn retro_done(&mut self, result: Result<Retro, String>) {
        if self.retro.take_if(|a| a.running()).is_none() {
            return; // stopped
        }
        self.modal = None;
        match result {
            Ok(done) => {
                let mut text = format!(
                    "retro done · {}, {} confirmed",
                    plural(done.added, "new finding"),
                    done.confirmed
                );
                if done.dismissed > 0 {
                    text += &format!(", {} dismissed", done.dismissed);
                }
                self.say(text, Tone::Good);
                self.view = View::Fixes;
                self.back = View::Fixes;
                self.pane = Pane::Fixes;
                self.category = None;
                self.load();
            }
            Err(why) => self.say(format!("nothing was added · {why}"), Tone::Warn),
        }
    }

    /// `x`: asks for the format.
    pub(super) fn ask_report(&mut self) {
        if self.selected_project().is_some() {
            self.modal = Some(Modal::Report(0));
        } else {
            self.say("there is no project to report on yet", Tone::Info);
        }
    }

    pub(super) fn write_report(&mut self, format: Format) {
        self.modal = None;
        let Some(project) = self.selected_project() else {
            return;
        };
        let contents = Contents {
            project,
            global: self.is_global(self.project),
            applied: &self.applied,
            since_days: self.config.since_days,
            now: self.now(),
            evidence: false,
        };
        match report::write(&self.env, format, &contents) {
            Ok(path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                self.say(format!("wrote {name}"), Tone::Good);
            }
            Err(e) => self.say(format!("no report written: {e}"), Tone::Warn),
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.close_retro();
    }
}
