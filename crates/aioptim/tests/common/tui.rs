//! The [`App`] on a fake machine, drawn on ratatui's test terminal at the prototype's 132×40.

use std::path::PathBuf;
use std::sync::Once;
use std::time::{Duration, Instant};

use aioptim::app::{App, Control, Options};
use aioptim_core::{Aioptim, Env, Filter};
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::style::{Color, Modifier};
use ratatui::Terminal;
use serde_json::json;
use tempfile::TempDir;

use super::transcript::{now, output, write, Transcript};

pub const W: u16 = 132;
pub const H: u16 = 40;

/// Prices that no release changes, as the newest table is used, in the format aioptim keeps them in.
const PRICES: &str = r#"{"source": "test", "date": "2099-01-02", "models": {
    "claude-opus-5-6": {"input": 5.0, "output": 25.0, "cache_read": 0.5, "cache_write": 6.25}}}"#;

/// A home with an aioptim folder in it, and no sessions.
pub struct Home {
    dir: TempDir,
    vars: Vec<(String, String)>,
}

impl Home {
    pub fn new() -> Self {
        // Dates are shown in local time.
        static UTC: Once = Once::new();
        UTC.call_once(|| std::env::set_var("TZ", "UTC"));
        let dir = TempDir::new().unwrap();
        let data = dir.path().join(".aioptim");
        write(&data.join("prices.json"), PRICES);
        let vars = vec![("AIOPTIM_HOME".to_owned(), data.display().to_string())];
        Home { dir, vars }
    }

    pub fn var(mut self, name: &str, value: &str) -> Self {
        self.vars.push((name.to_owned(), value.to_owned()));
        self
    }

    pub fn path(&self, file: &str) -> PathBuf {
        self.dir.path().join(file)
    }

    pub fn write(&self, file: &str, text: &str) {
        write(&self.path(file), text);
    }

    pub fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.path(file)).unwrap()
    }

    pub fn config(&self, text: &str) {
        self.write(".aioptim/config.toml", text);
    }

    /// Writes a session of `project`, `days` ago.
    pub fn session(&self, id: &str, project: &str, days: i64, build: impl Fn(&mut Transcript)) {
        let root = self.path(project);
        std::fs::create_dir_all(&root).unwrap();
        let mut t = Transcript::new(id, &root, days);
        build(&mut t);
        t.save(self.dir.path());
    }

    /// Two sessions that read one file again and again, which a line in CLAUDE.md fixes.
    pub fn re_reading() -> Self {
        let home = Home::new();
        home.write("code/shop/CLAUDE.md", "# Shop\n");
        home.write("code/shop/src/app.rs", "");
        for id in ["s1", "s2"] {
            home.session(id, "code/shop", 1, re_read);
        }
        home
    }

    /// Three projects with findings of several kinds, one without token counts, and a global
    /// setup.
    pub fn busy() -> Self {
        let home = Home::new();
        home.write(
            "code/shop/CLAUDE.md",
            "# Shop\n\nSetup: `docs/setup.md`.\nMain: `src/main.rs`\n",
        );
        home.write("code/shop/crates/app/main.rs", "");
        home.write("code/shop/src/app.rs", "");
        home.write(".claude/CLAUDE.md", "# Me\n\n- Never mock the database.\n");
        for i in 1..=4 {
            home.session(&format!("shop-{i}"), "code/shop", i, |t| {
                t.bash("rg main src", 2, "src/app.rs");
                re_read(t);
                t.edit("src/app.rs");
                for _ in 0..3 {
                    t.fail("pytest", 20, "pytest: command not found");
                }
                t.bash("cargo test", 40, "ok").calls(3);
            });
        }
        for i in 1..=3 {
            home.session(&format!("api-{i}"), "code/api", i * 4, |t| {
                t.read("src/lib.rs", 4000).edit("src/lib.rs");
                t.bash("cat big.log", 3, &output(30_000)).calls(12);
            });
        }
        for i in 1..=2 {
            let id = format!("site-{i}");
            home.session(&id, "code/site", i, |t| {
                for n in 0..3 {
                    uncounted_read(t, &format!("{id}-{n}"));
                }
            });
        }
        home
    }

    /// A fix that was applied 15 days ago, and did not help in the 12 sessions since.
    pub fn failed_fix() -> Self {
        let home = Home::new();
        home.write("code/shop/CLAUDE.md", "# Shop\n");
        home.write("code/shop/src/app.rs", "");
        for i in 16..=21 {
            home.session(&format!("before-{i}"), "code/shop", i, re_read);
        }
        home.apply(RE_READ, 15);
        for i in 1..=12 {
            home.session(&format!("after-{i}"), "code/shop", i, re_read);
        }
        home
    }

    pub fn env(&self) -> Env {
        let home = self.dir.path().to_path_buf();
        Env::new(home.clone(), home.join(".local/share"), self.vars.clone())
    }

    pub fn core(&self) -> Aioptim {
        let mut core = Aioptim::open(self.env()).unwrap();
        core.scan(&mut |_| {}).unwrap();
        core
    }

    /// Reads everything, as an earlier start did.
    pub fn scanned(self) -> Self {
        self.core();
        self
    }

    /// Applies the fix titled `title`, `days` ago.
    pub fn apply(&self, title: &str, days: i64) {
        let core = self.core();
        let filter = Filter {
            since: Some(now() - chrono::Duration::days(30)),
            min_sessions: 2,
            ..Filter::default()
        };
        let report = core.findings(&filter).unwrap();
        let f = report.findings().find(|f| f.title == title);
        let f = f.unwrap_or_else(|| panic!("no {title:?}"));
        let then = now() - chrono::Duration::days(days);
        core.apply(&core.preview(f).unwrap(), then).unwrap();
    }
}

/// What `re_read` gives.
pub const RE_READ: &str = "Stop re-reading src/app.rs";

pub fn re_read(t: &mut Transcript) {
    for _ in 0..3 {
        t.read("src/app.rs", 5000);
    }
    t.calls(2);
}

/// A read in a session that records no tokens.
fn uncounted_read(t: &mut Transcript, n: &str) {
    let id = format!("toolu_{n}");
    t.wait(5).record(json!({"type": "assistant", "message": {
        "id": format!("msg_{n}"), "type": "message", "role": "assistant",
        "model": "claude-opus-5-6",
        "content": [{"type": "tool_use", "id": id, "name": "Read",
            "input": {"file_path": "src/index.ts"}}]}}));
    t.wait(1).record(
        json!({"type": "user", "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": id, "content": output(5000)}]}}),
    );
}

pub struct Tui {
    pub app: App,
    term: Terminal<TestBackend>,
}

impl Tui {
    /// As it opens, before the threads have answered.
    pub fn opening(home: &Home) -> Self {
        Tui::sized(home, W, H)
    }

    pub fn sized(home: &Home, w: u16, h: u16) -> Self {
        Tui::with(home, w, h, true)
    }

    pub fn with(home: &Home, w: u16, h: u16, truecolor: bool) -> Self {
        let now = Some(now());
        let mut tui = Tui {
            app: App::open(home.env(), Options { now, truecolor }).unwrap(),
            term: Terminal::new(TestBackend::new(w, h)).unwrap(),
        };
        tui.draw();
        tui
    }

    /// Once everything is read.
    pub fn open(home: &Home) -> Self {
        let mut tui = Tui::opening(home);
        tui.settle();
        tui
    }

    fn draw(&mut self) {
        self.term.draw(|f| self.app.draw(f)).unwrap();
    }

    /// Ticks until the threads have nothing more to say.
    pub fn settle(&mut self) -> &mut Self {
        self.until("everything is read", |t| t.app.settled())
    }

    /// Ticks until this is true, for at most 30 seconds.
    pub fn until(&mut self, what: &str, done: impl Fn(&Tui) -> bool) -> &mut Self {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            // Few ticks, so that a toast is still there.
            self.app.tick();
            self.draw();
            if done(self) {
                return self;
            }
            assert!(Instant::now() < end, "never: {what}\n{}", self.screen());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Presses keys one after another, such as `jj`, or one key by its name, such as `enter`.
    pub fn press(&mut self, keys: &str) -> Control {
        let codes = match keys {
            "enter" => vec![KeyCode::Enter],
            "esc" => vec![KeyCode::Esc],
            "tab" => vec![KeyCode::Tab],
            "backspace" => vec![KeyCode::Backspace],
            "down" => vec![KeyCode::Down],
            "up" => vec![KeyCode::Up],
            "left" => vec![KeyCode::Left],
            "right" => vec![KeyCode::Right],
            keys => keys.chars().map(KeyCode::Char).collect(),
        };
        let mut control = Control::Continue;
        for code in codes {
            control = self.app.key(KeyEvent::new(code, KeyModifiers::NONE));
        }
        self.draw();
        control
    }

    /// Clicks in the middle of the first place that shows `text`.
    pub fn click(&mut self, text: &str) -> &mut Self {
        let (x, y) = self.at(text);
        let column = x + text.chars().count() as u16 / 2;
        self.mouse(MouseEventKind::Down(MouseButton::Left), column, y);
        self
    }

    pub fn mouse(&mut self, kind: MouseEventKind, column: u16, row: u16) {
        self.app.mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        });
        self.draw();
    }

    pub fn buffer(&self) -> &Buffer {
        self.term.backend().buffer()
    }

    fn lines(&self) -> Vec<String> {
        let b = self.buffer();
        let row = |y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect();
        (0..b.area.height).map(row).collect()
    }

    /// The text on screen, without the spaces at the end of the lines.
    pub fn screen(&self) -> String {
        let lines = self.lines();
        let lines: Vec<_> = lines.iter().map(|l| l.trim_end()).collect();
        lines.join("\n")
    }

    pub fn shows(&self, text: &str) -> bool {
        self.lines().iter().any(|l| l.contains(text))
    }

    #[track_caller]
    pub fn expect(&self, texts: &[&str]) {
        for text in texts {
            assert!(self.shows(text), "missing {text:?} in:\n{}", self.screen());
        }
    }

    #[track_caller]
    pub fn expect_not(&self, texts: &[&str]) {
        for text in texts {
            assert!(!self.shows(text), "{text:?} in:\n{}", self.screen());
        }
    }

    /// The first cell of `text`.
    #[track_caller]
    pub fn at(&self, text: &str) -> (u16, u16) {
        let found = self.lines().iter().enumerate().find_map(|(y, line)| {
            let at = line.find(text)?;
            Some((line[..at].chars().count() as u16, y as u16))
        });
        found.unwrap_or_else(|| panic!("no {text:?} in:\n{}", self.screen()))
    }

    /// The text colour where `text` starts.
    #[track_caller]
    pub fn colour(&self, text: &str) -> Color {
        self.buffer()[self.at(text)].fg
    }

    /// The text, then every run of cells of one style, so that a snapshot shows a changed colour
    /// too. What a release or the system changes is replaced.
    pub fn snapshot(&self) -> String {
        let version = env!("CARGO_PKG_VERSION");
        let mut out = self
            .screen()
            .replace(version, &"x".repeat(version.len()))
            .replace('\\', "/");
        out.push_str("\n\n");
        let b = self.buffer();
        let mut styles = vec![];
        for y in 0..b.area.height {
            let mut runs: Vec<(usize, u16)> = vec![];
            for x in 0..b.area.width {
                let cell = &b[(x, y)];
                // Nothing shows the text colour of a space.
                let fg = (cell.symbol() != " ").then_some(cell.fg);
                let style = (fg, cell.bg, cell.modifier.contains(Modifier::BOLD));
                let at = styles.iter().position(|s| *s == style).unwrap_or_else(|| {
                    styles.push(style);
                    styles.len() - 1
                });
                match runs.last_mut() {
                    Some((last, n)) if *last == at => *n += 1,
                    _ => runs.push((at, 1)),
                }
            }
            let runs: Vec<_> = runs.iter().map(|(at, n)| format!("{at}×{n}")).collect();
            out.push_str(&format!("{y:2}: {}\n", runs.join(" ")));
        }
        out.push('\n');
        for (i, (fg, bg, bold)) in styles.iter().enumerate() {
            let fg = fg.map_or("space".to_owned(), |c| c.to_string());
            let bold = if *bold { " bold" } else { "" };
            out.push_str(&format!("{i}: {fg} on {bg}{bold}\n"));
        }
        out
    }
}
