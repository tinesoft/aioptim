//! The terminal UI as a state machine, shaped by the prototype's `onKey`, `press` and `modal`. It
//! takes keys, clicks and ticks, and is drawn by [`crate::ui`]. It never waits: the
//! [`worker`]'s threads read the stores and answer it.
//!
//! Adding a screen: a [`View`], its keys in [`App::view_key`], its drawing in `ui::draw` and its
//! hints in `ui::chrome::hints`. Adding a modal: a [`Modal`], its keys in [`App::modal_key`], its
//! drawing in `ui::modals`.

mod changes;
mod retro;
mod settings;
mod worker;

use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use aioptim_core::{
    Aioptim, AppliedFix, Config, Env, Filter, Finding, FixKind, Group, LineChange, OpenOn, Preview,
    Progress, ProjectReport, Report, Result, SessionReport, SourceReport, Spend, ThemeMode,
    UndoPreview,
};
use chrono::{DateTime, Local, Utc};
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::Frame;

use crate::report::Format;
use crate::theme::Palette;
use crate::ui::canvas::Rect;
pub(crate) use retro::Asked;
pub(crate) use settings::SETTINGS;
use worker::{Act, News, Worker};

pub const TICK_MS: u64 = 120;
/// About 2.6 seconds.
const TOAST_TICKS: u64 = 22;
/// How often the screens catch up with a first scan.
const CATCH_UP: Duration = Duration::from_secs(4);

pub struct Options {
    /// A fixed clock, for tests.
    pub now: Option<DateTime<Utc>>,
    pub truecolor: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Continue,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
    /// The first scan.
    Splash,
    Fixes,
    Finding,
    Spend,
    Sessions,
    /// Before and after.
    Results,
    Sources,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pane {
    Projects,
    Fixes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sort {
    Impact,
    Tokens,
    Time,
    Sessions,
}

impl Sort {
    pub fn name(self) -> &'static str {
        match self {
            Sort::Impact => "impact",
            Sort::Tokens => "tokens",
            Sort::Time => "time",
            Sort::Sessions => "sessions",
        }
    }

    fn next(self) -> Sort {
        match self {
            Sort::Impact => Sort::Tokens,
            Sort::Tokens => Sort::Time,
            Sort::Time => Sort::Sessions,
            Sort::Sessions => Sort::Impact,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Modal {
    Help,
    Quit,
    /// Every screen, with the one picked.
    Screens(usize),
    /// Asks before the price table is downloaded.
    Prices,
    /// Asks before a fix is applied or undone; [`App::change`] is what it would write.
    Change,
    /// Asks before a retro runs; [`App::retro`] is what it would send.
    Retro,
    /// Asks for the format of a report: a place in [`Format::ALL`].
    Report(usize),
}

/// What the modal asks about.
#[derive(Debug, Clone)]
pub(crate) enum Change {
    Apply(Preview),
    Undo(UndoPreview),
}

/// A main screen, or one that is a dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Screen {
    Main(View),
    Retro,
    Report,
}

/// The screens the backquote key lists.
pub(crate) const SCREENS: [(&str, Screen); 9] = [
    ("1 · Fixes", Screen::Main(View::Fixes)),
    ("Finding and its fix", Screen::Main(View::Finding)),
    ("2 · Spend", Screen::Main(View::Spend)),
    ("3 · Sessions", Screen::Main(View::Sessions)),
    ("4 · Before and after", Screen::Main(View::Results)),
    ("Sources and tiers", Screen::Main(View::Sources)),
    ("Settings", Screen::Main(View::Settings)),
    ("LLM retro", Screen::Retro),
    ("Export a report", Screen::Report),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    Good,
    Info,
    Warn,
}

#[derive(Debug, Clone)]
pub(crate) struct Toast {
    pub text: String,
    pub tone: Tone,
    until: u64,
}

/// What a click does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Click {
    /// Like pressing the key.
    Press(KeyCode),
    Project(usize),
    /// A row of the list of fixes; a second click opens it.
    Fix(usize),
    OpenFix,
    Category(Option<Group>),
    /// Opens a finding of any project, by id.
    Finding(String),
    Session(usize),
    /// A row of before and after.
    Applied(usize),
    Harness(usize),
    Setting(usize),
    /// A setting and the place of one of its values.
    Choice(usize, usize),
    Screen(usize),
    /// A harness that can run the retro.
    Runner(usize),
    /// A format of a report.
    Format(usize),
    CloseModal,
    Nothing,
}

/// The scan that runs in the background.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Scan {
    pub progress: Option<Progress>,
    pub done: bool,
}

pub struct App {
    pub(crate) env: Env,
    pub(crate) options: Options,
    pub(crate) config: Config,
    pub(crate) prices_date: String,
    pub(crate) view: View,
    /// Where `esc` goes back to.
    back: View,
    pub(crate) pane: Pane,
    /// The project selected: a place in [`App::projects`].
    pub(crate) project: usize,
    /// The fix selected: a place in [`App::list`].
    fix: usize,
    pub(crate) category: Option<Group>,
    pub(crate) sort: Sort,
    pub(crate) dollars: bool,
    pub(crate) session: usize,
    /// The applied fix selected.
    pub(crate) result: usize,
    pub(crate) harness: usize,
    pub(crate) setting: usize,
    pub(crate) modal: Option<Modal>,
    pub(crate) toast: Option<Toast>,
    pub(crate) ticks: u64,
    pub(crate) scan: Scan,
    /// What the threads found. `None` until they did.
    pub(crate) report: Option<Report>,
    pub(crate) spend: Option<Spend>,
    pub(crate) sessions: Option<Vec<SessionReport>>,
    pub(crate) sources: Vec<SourceReport>,
    pub(crate) applied: Vec<AppliedFix>,
    pub(crate) change: Option<Change>,
    pub(crate) retro: Option<Asked>,
    /// How far the diff of the modal is scrolled.
    pub(crate) diff_top: Cell<usize>,
    /// A fix, undo or preview is under way.
    busy: bool,
    /// A file changed under this finding: preview it again once the findings are back.
    again: Option<String>,
    /// The finding that was previewed again, so that it isn't tried forever.
    changed: Option<String>,
    pub(crate) failed: Option<String>,
    /// First row shown of the lists that scroll.
    pub(crate) top: Tops,
    /// The subscriptions of the config file, when they aren't all or none.
    mixed: Option<Vec<aioptim_core::HarnessId>>,
    /// The number of the last question to the worker, and of the last one it answered in full.
    asked: u64,
    answered: u64,
    asked_at: Instant,
    worker: Worker,
    hits: Vec<(Rect, Click)>,
    copied: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Tops {
    pub projects: Cell<usize>,
    pub fixes: Cell<usize>,
    pub sessions: Cell<usize>,
    pub results: Cell<usize>,
}

impl App {
    /// Opens the database and starts reading what is new in the background.
    pub fn open(env: Env, options: Options) -> Result<App> {
        let core = Aioptim::open(env.clone())?;
        let config = core.config().clone();
        let first = match config.open_on {
            OpenOn::Fixes => View::Fixes,
            OpenOn::Spend => View::Spend,
            OpenOn::Sessions => View::Sessions,
        };
        let new = core.is_new()?;
        let mut app = App {
            prices_date: core.prices().date.clone(),
            view: if new { View::Splash } else { first },
            back: first,
            pane: Pane::Fixes,
            project: 0,
            fix: 0,
            category: None,
            sort: Sort::Impact,
            dollars: true,
            session: 0,
            result: 0,
            harness: 0,
            setting: 0,
            modal: None,
            toast: None,
            ticks: 0,
            scan: Scan::default(),
            report: None,
            spend: None,
            sessions: None,
            sources: vec![],
            applied: vec![],
            change: None,
            retro: None,
            diff_top: Cell::new(0),
            busy: false,
            again: None,
            changed: None,
            failed: None,
            top: Tops::default(),
            mixed: (!config.subscriptions.is_empty() && !config.all_subscriptions())
                .then(|| config.subscriptions.clone()),
            asked: 0,
            answered: 0,
            asked_at: Instant::now(),
            worker: Worker::start(env.clone()),
            hits: vec![],
            copied: None,
            env,
            options,
            config,
        };
        if let Some(problem) = app.config.problems.first().cloned() {
            app.say(problem, Tone::Warn);
        }
        app.worker.scan();
        if !new {
            app.load();
        }
        Ok(app)
    }

    pub fn draw(&mut self, frame: &mut Frame) {
        self.hits = crate::ui::draw(self, frame);
    }

    pub(crate) fn palette(&self) -> Palette {
        Palette::new(
            self.config.theme,
            self.config.accent,
            self.options.truecolor,
        )
    }

    /// Text to put on the clipboard.
    pub fn take_copied(&mut self) -> Option<String> {
        self.copied.take()
    }

    /// Whether everything is read and shown, so that nothing changes without the user.
    pub fn settled(&self) -> bool {
        let retro = self.retro.as_ref();
        let retro = retro.is_none_or(|a| a.ready.is_some() && !a.running());
        self.scan.done && self.answered == self.asked && !self.busy && self.again.is_none() && retro
    }

    pub(crate) fn today(&self) -> chrono::NaiveDate {
        self.now().with_timezone(&Local).date_naive()
    }

    /// `last 30 days`.
    pub(crate) fn last(&self) -> String {
        match self.config.since_days {
            Some(1) => "last day".to_owned(),
            Some(n) => format!("last {n} days"),
            None => "all time".to_owned(),
        }
    }

    /// `in 30 days`.
    pub(crate) fn window(&self) -> String {
        match self.config.since_days {
            Some(1) => "in one day".to_owned(),
            Some(n) => format!("in {n} days"),
            None => "in all sessions".to_owned(),
        }
    }

    fn now(&self) -> DateTime<Utc> {
        self.options.now.unwrap_or_else(Utc::now)
    }

    // ---- what the threads say

    pub fn tick(&mut self) {
        self.ticks += 1;
        if self.toast.as_ref().is_some_and(|t| t.until <= self.ticks) {
            self.toast = None;
        }
        while let Some(news) = self.worker.news() {
            self.learn(news);
        }
        let waiting = self.view == View::Splash || self.answered < self.asked;
        if !self.scan.done && !waiting && self.asked_at.elapsed() > CATCH_UP {
            self.load();
        }
    }

    fn load(&mut self) {
        self.asked += 1;
        self.asked_at = Instant::now();
        self.worker.load(self.asked, self.filter());
    }

    fn filter(&self) -> Filter {
        let days = self.config.since_days.map(i64::from);
        Filter {
            since: days.map(|n| self.now() - chrono::Duration::days(n)),
            min_sessions: self.config.min_sessions,
            ..Filter::default()
        }
    }

    fn learn(&mut self, news: News) {
        match news {
            News::Reading(progress) => self.scan.progress = Some(progress),
            News::Read(changed) => {
                self.scan.done = true;
                if changed > 0 || self.asked == 0 {
                    self.load();
                }
            }
            News::ReadFailed(why) => {
                self.scan.done = true;
                self.say(format!("can't read the sessions: {why}"), Tone::Warn);
                self.load();
            }
            News::Overview(n, sources, spend, applied) if n == self.asked => {
                self.result = self.result.min(applied.len().saturating_sub(1));
                self.applied = applied;
                self.sources = sources;
                self.spend = Some(spend);
            }
            News::Findings(n, report) if n == self.asked => {
                self.replace_report(report);
                self.failed = None;
                if let Some(f) = self.again.take().and_then(|id| self.finding(&id).cloned()) {
                    self.act(Act::Preview(Box::new(f)));
                }
                if self.view == View::Splash && self.scan.done {
                    self.view = self.back;
                }
            }
            News::Sessions(n, sessions) if n == self.asked => {
                let selected = self.selected_session().map(|s| s.session.clone());
                let at = sessions
                    .iter()
                    .position(|s| Some(&s.session) == selected.as_ref());
                self.session = at.unwrap_or(0);
                self.sessions = Some(sessions);
                self.answered = n;
            }
            News::LoadFailed(n, why) if n == self.asked => {
                self.failed = Some(why);
                self.again = None;
                self.answered = n;
                if self.view == View::Splash && self.scan.done {
                    self.view = self.back;
                }
            }
            News::Prices(Ok(n)) => {
                self.prices_date = aioptim_core::Prices::read(&self.env).date;
                self.say(
                    format!("saved {}", crate::text::plural(n as u32, "model price")),
                    Tone::Good,
                );
                self.load();
            }
            News::Prices(Err(why)) => self.say(format!("nothing downloaded: {why}"), Tone::Warn),
            News::Preview(f, result) => self.previewed(&f, result),
            News::Applied(result) => self.was_applied(result),
            News::UndoPreview(result) => {
                self.busy = false;
                match result {
                    Ok(preview) => self.ask_about(Change::Undo(preview)),
                    Err(e) => self.say(e.to_string(), Tone::Warn),
                }
            }
            News::Undone(result) => self.was_undone(result),
            News::RetroReady(project, result) => self.retro_ready(&project, result),
            News::RetroDone(result) => self.retro_done(result),
            // An answer to an older question.
            _ => {}
        }
    }

    /// Keeps the same project and the same fix selected.
    fn replace_report(&mut self, report: Report) {
        let project = self.selected_project().map(|p| p.path.clone());
        let finding = self.selected_fix().map(|f| f.id.clone());
        self.report = Some(report);
        if let Some(path) = project {
            let at = self.projects().iter().position(|p| p.path == path);
            self.project = at.unwrap_or(0);
        }
        let at = finding.and_then(|id| self.list().iter().position(|f| f.id == id));
        match at {
            Some(at) => self.fix = at,
            None => {
                self.fix = 0;
                if self.view == View::Finding {
                    self.view = View::Fixes;
                }
            }
        }
    }

    // ---- what the screens show

    /// The projects, then the user's global setup.
    pub(crate) fn projects(&self) -> Vec<&ProjectReport> {
        let report = self.report.iter();
        report
            .flat_map(|r| r.projects.iter().chain(&r.global))
            .collect()
    }

    pub(crate) fn is_global(&self, at: usize) -> bool {
        self.report.as_ref().is_some_and(|r| at == r.projects.len())
    }

    pub(crate) fn selected_project(&self) -> Option<&ProjectReport> {
        self.projects().get(self.project).copied()
    }

    /// What each project is called: its folder, with the one around it when two are the same.
    pub(crate) fn names(&self) -> HashMap<&str, String> {
        let paths = self.report.iter().flat_map(|r| &r.projects);
        let paths: Vec<&str> = paths.map(|p| p.path.as_str()).collect();
        let last = |path: &str, n: usize| -> String {
            let parts: Vec<_> = Path::new(path)
                .iter()
                .map(|p| p.to_string_lossy())
                .collect();
            parts[parts.len().saturating_sub(n)..].join("/")
        };
        let mut seen: HashMap<String, usize> = HashMap::new();
        for path in &paths {
            *seen.entry(last(path, 1)).or_default() += 1;
        }
        let name = |path: &str| match last(path, 1) {
            name if name.is_empty() => "(no project)".to_owned(),
            name if seen.get(&name).is_some_and(|n| *n > 1) => last(path, 2),
            name => name,
        };
        paths.iter().map(|path| (*path, name(path))).collect()
    }

    /// The name of a project, by path.
    pub(crate) fn name(&self, path: &str) -> String {
        self.names().remove(path).unwrap_or_else(|| path.to_owned())
    }

    /// The findings of the selected project, filtered and sorted.
    pub(crate) fn list(&self) -> Vec<&Finding> {
        let mut list: Vec<&Finding> = self
            .selected_project()
            .iter()
            .flat_map(|p| &p.findings)
            .filter(|f| self.category.is_none_or(|c| f.group == c))
            .collect();
        // They come sorted by impact, and the sort is stable.
        match self.sort {
            Sort::Impact => {}
            Sort::Tokens => list.sort_by_key(|f| std::cmp::Reverse(f.saving.tokens)),
            Sort::Time => list.sort_by_key(|f| std::cmp::Reverse(f.saving.ms)),
            Sort::Sessions => list.sort_by_key(|f| std::cmp::Reverse(f.sessions)),
        }
        list.sort_by_key(|f| !f.is_open());
        list
    }

    pub(crate) fn selected_fix(&self) -> Option<&Finding> {
        self.list().get(self.fix).copied()
    }

    pub(crate) fn selected_fix_at(&self) -> usize {
        self.fix
    }

    pub(crate) fn selected_session(&self) -> Option<&SessionReport> {
        self.sessions.as_ref()?.get(self.session)
    }

    /// Findings with a fix still to make, in every project.
    pub(crate) fn open_findings(&self) -> impl Iterator<Item = &Finding> {
        let all = self.report.iter().flat_map(Report::findings);
        all.filter(|f| f.is_open())
    }

    pub(crate) fn finding(&self, id: &str) -> Option<&Finding> {
        let mut all = self.report.iter().flat_map(Report::findings);
        all.find(|f| f.id == id)
    }

    // ---- what the user does

    pub(crate) fn say(&mut self, text: impl Into<String>, tone: Tone) {
        self.toast = Some(Toast {
            text: text.into(),
            tone,
            until: self.ticks + TOAST_TICKS,
        });
    }

    /// Shows a main view; `esc` comes back to it.
    fn go(&mut self, view: View) {
        self.view = view;
        self.back = view;
        self.modal = None;
    }

    fn select_project(&mut self, at: usize) {
        self.project = at;
        self.fix = 0;
    }

    /// Shows a finding of any project.
    fn open_finding(&mut self, id: &str) {
        let has = |p: &&ProjectReport| p.findings.iter().any(|f| f.id == id);
        let Some(at) = self.projects().iter().position(has) else {
            return self.say("this finding is no longer there", Tone::Info);
        };
        self.category = None;
        self.sort = Sort::Impact;
        self.pane = Pane::Fixes;
        self.project = at;
        self.fix = self.list().iter().position(|f| f.id == id).unwrap_or(0);
        self.back = View::Fixes;
        self.view = View::Finding;
    }

    pub fn mouse(&mut self, m: MouseEvent) -> Control {
        match m.kind {
            MouseEventKind::ScrollDown => return self.press(KeyCode::Down),
            MouseEventKind::ScrollUp => return self.press(KeyCode::Up),
            MouseEventKind::Down(MouseButton::Left) => {}
            _ => return Control::Continue,
        }
        let (x, y) = (i32::from(m.column), i32::from(m.row));
        let under = self.hits.iter().rev().find(|(r, _)| r.contains(x, y));
        let Some((_, click)) = under.cloned() else {
            return Control::Continue;
        };
        match click {
            Click::Press(key) => return self.press(key),
            Click::Project(i) => {
                self.select_project(i);
                self.pane = Pane::Projects;
            }
            Click::Fix(i) if self.fix == i && self.pane == Pane::Fixes => self.view = View::Finding,
            Click::Fix(i) => {
                self.fix = i;
                self.pane = Pane::Fixes;
            }
            Click::OpenFix => self.view = View::Finding,
            Click::Category(c) => {
                self.category = c;
                self.fix = 0;
            }
            Click::Finding(id) => self.open_finding(&id),
            Click::Session(i) => self.session = i,
            Click::Applied(i) => self.result = i,
            Click::Harness(i) => self.harness = i,
            Click::Setting(i) => self.setting = i,
            Click::Choice(setting, value) => {
                self.setting = setting;
                self.choose(value);
            }
            Click::Screen(i) => self.jump(i),
            Click::Runner(i) => self.pick_runner(i),
            Click::Format(i) => self.modal = Some(Modal::Report(i)),
            // A click beside the dialog is no reason to stop a retro that costs tokens.
            Click::CloseModal if self.retro.as_ref().is_some_and(Asked::running) => {}
            Click::CloseModal => return self.press(KeyCode::Esc),
            Click::Nothing => {}
        }
        Control::Continue
    }

    pub fn key(&mut self, k: KeyEvent) -> Control {
        if k.kind == KeyEventKind::Release {
            return Control::Continue;
        }
        if k.modifiers.contains(KeyModifiers::CONTROL) {
            return match k.code {
                KeyCode::Char('c') => Control::Quit,
                _ => Control::Continue,
            };
        }
        if k.modifiers.contains(KeyModifiers::ALT) {
            return Control::Continue;
        }
        self.press(k.code)
    }

    fn press(&mut self, key: KeyCode) -> Control {
        let key = match key {
            KeyCode::Char('j') => KeyCode::Down,
            KeyCode::Char('k') => KeyCode::Up,
            KeyCode::Char('h') => KeyCode::Left,
            KeyCode::Char('l') => KeyCode::Right,
            KeyCode::BackTab => KeyCode::Tab,
            key => key,
        };
        if let Some(modal) = self.modal {
            return self.modal_key(modal, key);
        }
        if self.view == View::Splash {
            match key {
                KeyCode::Esc => {
                    self.view = self.back;
                    if self.asked == 0 {
                        self.load();
                    }
                }
                KeyCode::Char('q') => self.modal = Some(Modal::Quit),
                _ => {}
            }
            return Control::Continue;
        }
        match key {
            KeyCode::Char('1') => self.go(View::Fixes),
            KeyCode::Char('2') => self.go(View::Spend),
            KeyCode::Char('3') => self.go(View::Sessions),
            KeyCode::Char('4') => self.go(View::Results),
            KeyCode::Char('S') => self.view = View::Sources,
            KeyCode::Char('s') => self.view = View::Settings,
            KeyCode::Char('`') => self.modal = Some(Modal::Screens(0)),
            KeyCode::Char('?') => self.modal = Some(Modal::Help),
            KeyCode::Char('q') => self.modal = Some(Modal::Quit),
            KeyCode::Char('$') => self.dollars = !self.dollars,
            KeyCode::Char('t') => {
                self.config.theme = match self.config.theme {
                    ThemeMode::Dark => ThemeMode::Light,
                    ThemeMode::Light => ThemeMode::Dark,
                };
                self.save();
            }
            KeyCode::Char('A') => {
                self.config.accent = settings::next(aioptim_core::Accent::ALL, self.config.accent);
                self.save();
            }
            KeyCode::Char('r') => self.ask_retro(),
            KeyCode::Char('x') => self.ask_report(),
            KeyCode::Esc => {
                self.view = match self.view {
                    View::Finding => View::Fixes,
                    _ => self.back,
                }
            }
            key => self.view_key(key),
        }
        Control::Continue
    }

    fn view_key(&mut self, key: KeyCode) {
        let step = |at: usize, n: usize| match key {
            KeyCode::Down => (at + 1).min(n.saturating_sub(1)),
            KeyCode::Up => at.saturating_sub(1),
            _ => at,
        };
        match (self.view, key) {
            (View::Fixes | View::Finding, KeyCode::Char('a')) => self.apply(),
            (View::Fixes | View::Finding | View::Results, KeyCode::Char('u')) => self.undo(),
            (View::Results, KeyCode::Down | KeyCode::Up) => {
                self.result = step(self.result, self.applied.len());
            }
            (View::Results, KeyCode::Enter) => {
                let failed = self.applied.get(self.result).filter(|a| a.failed());
                if let Some(id) = failed.map(|a| a.finding.clone()) {
                    self.open_finding(&id);
                }
            }
            (View::Fixes | View::Finding, KeyCode::Char('c')) => self.copy(),
            (View::Fixes | View::Finding, KeyCode::Char('i')) => self.ignore(),
            (View::Finding, KeyCode::Char('n') | KeyCode::Right | KeyCode::Down) => {
                self.fix = (self.fix + 1) % self.list().len().max(1);
            }
            (View::Finding, KeyCode::Char('N') | KeyCode::Left | KeyCode::Up) => {
                let n = self.list().len().max(1);
                self.fix = (self.fix + n - 1) % n;
            }
            (View::Fixes, KeyCode::Left) => self.pane = Pane::Projects,
            (View::Fixes, KeyCode::Right) => self.pane = Pane::Fixes,
            (View::Fixes, KeyCode::Tab) => {
                self.pane = match self.pane {
                    Pane::Projects => Pane::Fixes,
                    Pane::Fixes => Pane::Projects,
                }
            }
            (View::Fixes, KeyCode::Char('f')) => {
                let all = &CATEGORIES;
                let at = all.iter().position(|c| *c == self.category).unwrap_or(0);
                self.category = all[(at + 1) % all.len()];
                self.fix = 0;
            }
            (View::Fixes, KeyCode::Char('o')) => {
                self.sort = self.sort.next();
                self.fix = 0;
            }
            (View::Fixes, KeyCode::Down | KeyCode::Up) => match self.pane {
                Pane::Projects => self.select_project(step(self.project, self.projects().len())),
                Pane::Fixes => self.fix = step(self.fix, self.list().len()),
            },
            (View::Fixes, KeyCode::Enter) => match self.pane {
                Pane::Projects => self.pane = Pane::Fixes,
                Pane::Fixes if self.selected_fix().is_some() => self.view = View::Finding,
                Pane::Fixes => {}
            },
            (View::Sessions, KeyCode::Down | KeyCode::Up) => {
                let n = self.sessions.as_ref().map_or(0, Vec::len);
                self.session = step(self.session, n);
            }
            (View::Sessions, KeyCode::Enter) => {
                let first = self.selected_session().and_then(|s| s.findings.first());
                if let Some(id) = first.cloned() {
                    self.open_finding(&id);
                }
            }
            (View::Sources, KeyCode::Down | KeyCode::Up) => {
                self.harness = step(self.harness, self.sources.len());
            }
            (View::Settings, KeyCode::Down | KeyCode::Up) => {
                self.setting = step(self.setting, SETTINGS.len());
            }
            (View::Settings, KeyCode::Left) => self.change(false),
            (View::Settings, KeyCode::Right | KeyCode::Enter) => self.change(true),
            _ => {}
        }
    }

    fn modal_key(&mut self, modal: Modal, key: KeyCode) -> Control {
        match (modal, key) {
            (Modal::Quit, KeyCode::Char('q') | KeyCode::Enter) => return Control::Quit,
            (Modal::Retro, KeyCode::Esc) => self.close_retro(),
            (_, KeyCode::Esc) | (Modal::Help, KeyCode::Char('?')) => self.modal = None,
            (Modal::Screens(at), KeyCode::Down) => {
                self.modal = Some(Modal::Screens((at + 1).min(SCREENS.len() - 1)));
            }
            (Modal::Screens(at), KeyCode::Up) => {
                self.modal = Some(Modal::Screens(at.saturating_sub(1)));
            }
            (Modal::Screens(at), KeyCode::Enter) => self.jump(at),
            (Modal::Change, KeyCode::Down) => self.diff_top.set(self.diff_top.get() + 1),
            (Modal::Change, KeyCode::Up) => {
                self.diff_top.set(self.diff_top.get().saturating_sub(1));
            }
            (Modal::Change, KeyCode::Char('c'))
                if matches!(self.change, Some(Change::Apply(_))) =>
            {
                self.copy();
            }
            (Modal::Change, KeyCode::Enter) => self.confirm(),
            (Modal::Retro, KeyCode::Left) => self.next_runner(false),
            (Modal::Retro, KeyCode::Right) => self.next_runner(true),
            (Modal::Retro, KeyCode::Enter) => self.run_retro(),
            (Modal::Report(at), KeyCode::Down) => {
                self.modal = Some(Modal::Report((at + 1).min(Format::ALL.len() - 1)));
            }
            (Modal::Report(at), KeyCode::Up) => {
                self.modal = Some(Modal::Report(at.saturating_sub(1)));
            }
            (Modal::Report(at), KeyCode::Enter) => self.write_report(Format::ALL[at]),
            (Modal::Prices, KeyCode::Enter) => {
                self.modal = None;
                let today = self.now().with_timezone(&Local).format("%Y-%m-%d");
                self.worker.download_prices(today.to_string());
                self.say("downloading the prices…", Tone::Info);
            }
            _ => {}
        }
        Control::Continue
    }

    fn jump(&mut self, at: usize) {
        self.modal = None;
        let view = match SCREENS[at].1 {
            Screen::Main(view) => view,
            Screen::Retro => return self.ask_retro(),
            Screen::Report => return self.ask_report(),
        };
        match view {
            View::Finding if self.selected_fix().is_none() => {
                self.say("there is no finding to show", Tone::Info);
            }
            view @ (View::Fixes | View::Spend | View::Sessions | View::Results) => self.go(view),
            view => self.view = view,
        }
    }

    fn copy(&mut self) {
        let Some(f) = self.selected_fix() else { return };
        let (text, said) = copied(f);
        self.copied = Some(text);
        self.say(said, Tone::Good);
    }

    fn ignore(&mut self) {
        let Some(id) = self.selected_fix().map(|f| f.id.clone()) else {
            return;
        };
        self.config.ignored.push(id.clone());
        if !self.save() {
            self.config.ignored.pop();
            return;
        }
        if let Some(report) = &mut self.report {
            for p in report.projects.iter_mut().chain(&mut report.global) {
                p.findings.retain(|f| f.id != id);
            }
        }
        for s in self.sessions.iter_mut().flatten() {
            s.findings.retain(|f| *f != id);
        }
        self.fix = self.fix.min(self.list().len().saturating_sub(1));
        self.view = View::Fixes;
        self.say("ignored · listed in config.toml", Tone::Info);
    }
}

pub(crate) const CATEGORIES: [Option<Group>; 5] = [
    None,
    Some(Group::Tokens),
    Some(Group::Wandering),
    Some(Group::Steering),
    Some(Group::Corrections),
];

/// What `c` puts on the clipboard, and what it says.
fn copied(f: &Finding) -> (String, &'static str) {
    if let Some(brief) = &f.fix.brief {
        return (brief.clone(), "task copied · paste it into a session");
    }
    if f.fix.kind == FixKind::Habit {
        return (f.fix.text.clone(), "advice copied");
    }
    let mut out = String::new();
    if let Some(target) = &f.fix.target {
        out.push_str(target);
        out.push('\n');
    }
    for change in &f.fix.diff {
        let (sign, line) = match change {
            LineChange::Add(line) => ('+', line),
            LineChange::Remove(line) => ('-', line),
        };
        out.push_str(&format!("{sign} {line}\n"));
    }
    (out, "fix copied")
}
