//! The command palette: what works in the view under it, found by typing.

use ratatui::crossterm::event::KeyCode;

use super::changes::FixAction;
use super::settings::{Setting, SETTINGS};
use super::{App, Control, Modal, View};
use crate::runner;

/// What the user typed, and the command picked among those that match.
#[derive(Debug, Clone, Default)]
pub(crate) struct CommandSearch {
    pub query: String,
    /// The command, not its row: rows move when the findings load meanwhile. `None` when nothing
    /// matched.
    picked: Option<Command>,
    /// A harness that can run a retro was there when the palette opened.
    runner: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Like pressing the key.
    Press(char),
    OpenFinding,
    UpdatePrices,
}

impl Command {
    /// The key that does the same without the palette; empty when there is none.
    pub(crate) fn key(self) -> String {
        match self {
            Command::Press(key) => key.to_string(),
            Command::OpenFinding => "enter".to_owned(),
            Command::UpdatePrices => String::new(),
        }
    }
}

impl App {
    pub(super) fn open_commands(&mut self) {
        self.search = CommandSearch {
            runner: !runner::installed(&self.env).is_empty(),
            ..CommandSearch::default()
        };
        self.pick_first();
        self.modal = Some(Modal::Commands);
    }

    fn pick_first(&mut self) {
        self.search.picked = self.commands().first().map(|(_, command)| *command);
    }

    /// The commands that match what was typed, with their labels.
    pub(crate) fn commands(&self) -> Vec<(&'static str, Command)> {
        use Command::Press;
        let mut all = vec![
            ("Go to Fixes", Press('1')),
            ("Go to Spend", Press('2')),
            ("Go to Sessions", Press('3')),
            ("Go to Before and after", Press('4')),
            ("Open Sources", Press('S')),
            ("Open Settings", Press('s')),
        ];
        let on_fixes = self.view == View::Fixes;
        if on_fixes || self.view == View::Finding {
            if let Some(f) = self.selected_fix() {
                if on_fixes {
                    all.push(("Open the selected finding", Command::OpenFinding));
                }
                all.extend(FixAction::of(f).map(|action| match action {
                    FixAction::Apply => ("Apply the selected fix", Press('a')),
                    FixAction::MarkDone => ("Mark the selected fix as done", Press('a')),
                    FixAction::Undo => ("Undo the selected fix", Press('u')),
                }));
                all.push(("Copy the selected fix", Press('c')));
                all.push(("Ignore the selected finding", Press('i')));
                if !on_fixes {
                    all.push(("Next finding", Press('n')));
                    all.push(("Previous finding", Press('N')));
                }
            }
            if on_fixes {
                all.push(("Filter by the next kind", Press('f')));
                all.push(("Change the sort order", Press('o')));
            }
        }
        if self.view == View::Results && !self.applied.is_empty() {
            all.push(("Undo the selected fix", Press('u')));
        }
        if self.search.runner && self.retro_project().is_some() {
            all.push(("Run an LLM retro", Press('r')));
        }
        if self.selected_project().is_some() {
            all.push(("Export a report", Press('x')));
        }
        all.extend([
            ("Update the prices", Command::UpdatePrices),
            ("Show or hide dollars", Press('$')),
            ("Switch theme (dark / light)", Press('t')),
            ("Change the accent", Press('A')),
            ("Help", Press('?')),
            ("Quit", Press('q')),
        ]);
        let query = self.search.query.trim().to_lowercase();
        all.retain(|(label, _)| label.to_lowercase().contains(&query));
        all
    }

    /// The row of the command picked. `None` once it no longer works, so that enter doesn't run
    /// another in its place.
    pub(crate) fn picked_command(&self, commands: &[(&str, Command)]) -> Option<usize> {
        match self.search.picked {
            Some(picked) => commands.iter().position(|(_, command)| *command == picked),
            None => (!commands.is_empty()).then_some(0),
        }
    }

    /// `key` as it was typed: letters go to the filter, even those that move elsewhere.
    pub(super) fn search_key(&mut self, key: KeyCode) -> Control {
        let commands = self.commands();
        let at = self.picked_command(&commands);
        let pick = |row: usize| commands.get(row).or(commands.last()).map(|(_, c)| *c);
        match key {
            KeyCode::Esc => self.modal = None,
            KeyCode::Char(':' | '`') if self.search.query.is_empty() => self.modal = None,
            KeyCode::Down => self.search.picked = pick(at.map_or(0, |at| at + 1)),
            KeyCode::Up => self.search.picked = pick(at.map_or(0, |at| at.saturating_sub(1))),
            KeyCode::Enter => {
                if let Some((_, command)) = at.and_then(|at| commands.get(at)) {
                    return self.run(*command);
                }
            }
            KeyCode::Backspace => {
                self.search.query.pop();
                self.pick_first();
            }
            KeyCode::Char(c) => {
                self.search.query.push(c);
                self.pick_first();
            }
            _ => {}
        }
        Control::Continue
    }

    pub(super) fn run(&mut self, command: Command) -> Control {
        self.modal = None;
        match command {
            Command::Press(key) => return self.press(KeyCode::Char(key)),
            Command::OpenFinding => self.view = View::Finding,
            Command::UpdatePrices => {
                let at = SETTINGS.iter().position(|s| *s == Setting::Prices);
                self.setting = at.unwrap_or(self.setting);
                self.view = View::Settings;
                self.modal = Some(Modal::Prices);
            }
        }
        Control::Continue
    }
}
