//! The threads behind the screens: one reads the stores, one answers questions about what is
//! measured so far. The database lets one write while the other reads, so the terminal UI is
//! usable during a first scan, and never waits for either.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;

use aioptim_core::{
    Aioptim, AppliedFix, Env, Filter, Finding, Preview, Prices, Progress, Report, Result,
    SessionReport, SourceReport, Spend, UndoPreview,
};
use chrono::{DateTime, Utc};

/// What the threads found out.
pub(crate) enum News {
    Reading(Progress),
    /// Every store file is read; how many were new or changed.
    Read(usize),
    ReadFailed(String),
    /// The parts of an answer to `Ask::Load`, quickest first, with the number of the question.
    Overview(u64, Vec<SourceReport>, Spend, Vec<AppliedFix>),
    Findings(u64, Report),
    Sessions(u64, Vec<SessionReport>),
    LoadFailed(u64, String),
    /// How many prices were downloaded.
    Prices(std::result::Result<usize, String>),
    Preview(Box<Finding>, Result<Preview>),
    Applied(Result<AppliedFix>),
    UndoPreview(Result<UndoPreview>),
    Undone(Result<()>),
}

/// What the user does with a fix.
pub(crate) enum Act {
    Preview(Box<Finding>),
    Apply(Preview, DateTime<Utc>),
    MarkDone(Box<Finding>, DateTime<Utc>),
    PreviewUndo(String),
    Undo(UndoPreview),
}

enum Ask {
    Load(u64, Filter),
}

pub(crate) struct Worker {
    env: Env,
    ask: Sender<Ask>,
    tell: Sender<News>,
    news: Receiver<News>,
}

/// Rows of the Sessions screen.
const SESSIONS: usize = 50;

impl Worker {
    pub fn start(env: Env) -> Worker {
        let (tell, news) = channel();
        let (ask, asked) = channel();
        let answers = (env.clone(), tell.clone());
        thread::spawn(move || answer(&answers.0, &asked, &answers.1));
        Worker {
            env,
            ask,
            tell,
            news,
        }
    }

    /// Reads the store files that are new or changed.
    pub fn scan(&self) {
        let (env, tell) = (self.env.clone(), self.tell.clone());
        thread::spawn(move || {
            let scan = || {
                Aioptim::open(env)?.scan(&mut |p| {
                    let _ = tell.send(News::Reading(p));
                })
            };
            let _ = tell.send(match scan() {
                Ok(summary) => News::Read(summary.read),
                Err(e) => News::ReadFailed(e.to_string()),
            });
        });
    }

    pub fn load(&self, n: u64, filter: Filter) {
        let _ = self.ask.send(Ask::Load(n, filter));
    }

    pub fn act(&self, act: Act) {
        let (env, tell) = (self.env.clone(), self.tell.clone());
        thread::spawn(move || {
            let core = Aioptim::open(env);
            let _ = tell.send(match act {
                Act::Preview(f) => {
                    let preview = core.and_then(|c| c.preview(&f));
                    News::Preview(f, preview)
                }
                Act::Apply(preview, now) => {
                    News::Applied(core.and_then(|c| c.apply(&preview, now)))
                }
                Act::MarkDone(f, now) => News::Applied(core.and_then(|c| c.mark_done(&f, now))),
                Act::PreviewUndo(id) => News::UndoPreview(core.and_then(|c| c.preview_undo(&id))),
                Act::Undo(preview) => News::Undone(core.and_then(|c| c.undo(&preview))),
            });
        });
    }

    /// Downloads the price table. Only after the user said yes.
    pub fn download_prices(&self, today: String) {
        let (env, tell) = (self.env.clone(), self.tell.clone());
        thread::spawn(move || {
            let done = crate::download_prices(&env, &today)
                .map(|p: Prices| p.models.len())
                .map_err(|e| e.to_string());
            let _ = tell.send(News::Prices(done));
        });
    }

    pub fn news(&self) -> Option<News> {
        self.news.try_recv().ok()
    }
}

fn answer(env: &Env, asked: &Receiver<Ask>, tell: &Sender<News>) {
    while let Ok(ask) = asked.recv() {
        // Only the last question still matters.
        let Ask::Load(n, filter) = asked.try_iter().last().unwrap_or(ask);
        if let Err(e) = load(env, n, &filter, tell) {
            let _ = tell.send(News::LoadFailed(n, e.to_string()));
        }
    }
}

fn load(env: &Env, n: u64, filter: &Filter, tell: &Sender<News>) -> Result<()> {
    let core = Aioptim::open(env.clone())?;
    let _ = tell.send(News::Overview(
        n,
        core.sources()?,
        core.spend(filter)?,
        core.applied()?,
    ));
    let report = core.findings(filter)?;
    let _ = tell.send(News::Findings(n, report.clone()));
    let sessions = core.sessions(filter, &report, SESSIONS)?;
    let _ = tell.send(News::Sessions(n, sessions));
    Ok(())
}
