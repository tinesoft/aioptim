//! The interactive terminal, ported from aigrep: raw mode, alternate screen, mouse, and the loop
//! that feeds keys, clicks and ticks to the [`App`].

use std::io;
use std::time::{Duration, Instant};

use aioptim_core::Env;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::Terminal;

use crate::app::{App, Control, Options, TICK_MS};
use crate::{clipboard, theme, Outcome};

type Term = Terminal<CrosstermBackend<io::Stdout>>;

pub(crate) fn run(env: Env) -> Outcome {
    let options = Options {
        now: None,
        truecolor: theme::truecolor(&env),
    };
    // Before raw mode: a failure must not leave the shell in it.
    let mut app = App::open(env.clone(), options)?;
    let mut term = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = restore();
        before(info);
    }));
    enable_raw_mode()?;
    let result = execute!(io::stdout(), EnterAlternateScreen, EnableMouseCapture)
        .and_then(|()| run_loop(&mut term, &mut app, &env));
    restore()?;
    term.show_cursor()?;
    Ok(result?)
}

fn restore() -> io::Result<()> {
    disable_raw_mode()?;
    execute!(io::stdout(), DisableMouseCapture, LeaveAlternateScreen)
}

fn run_loop(term: &mut Term, app: &mut App, env: &Env) -> io::Result<()> {
    let tick = Duration::from_millis(TICK_MS);
    let mut last = Instant::now();
    loop {
        term.draw(|f| app.draw(f))?;
        if event::poll(tick.saturating_sub(last.elapsed()))? {
            let control = match event::read()? {
                Event::Key(k) => app.key(k),
                Event::Mouse(m) => app.mouse(m),
                _ => Control::Continue,
            };
            if let Some(text) = app.take_copied() {
                clipboard::copy(env, &text, term.backend_mut())?;
            }
            if control == Control::Quit {
                return Ok(());
            }
        }
        if last.elapsed() >= tick {
            app.tick();
            last = Instant::now();
        }
    }
}
