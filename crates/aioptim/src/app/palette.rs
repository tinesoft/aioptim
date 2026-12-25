//! The command palette: what works in the view under it, found by typing.

use aioptim_core::FixKind;
use ratatui::crossterm::event::KeyCode;

use super::settings::{Setting, SETTINGS};
use super::{App, Control, Modal, View};

/// What the user typed, and the command picked among those that match.
#[derive(Debug, Clone, Default)]
pub(crate) struct CommandSearch {
    pub query: String,
    at: usize,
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
    pub(super) fn open_palette(&mut self) {
        self.palette = CommandSearch::default();
        self.modal = Some(Modal::Palette);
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
                if f.is_applied() {
                    all.push(("Undo the selected fix", Press('u')));
                } else if f.is_open() && f.fix.kind == FixKind::Habit {
                    all.push(("Mark the selected fix as done", Press('a')));
                } else if f.is_open() && !f.fix.edits.is_empty() {
                    all.push(("Apply the selected fix", Press('a')));
                }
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
        all.extend([
            ("Run an LLM retro", Press('r')),
            ("Export a report", Press('x')),
            ("Update the prices", Command::UpdatePrices),
            ("Show or hide dollars", Press('$')),
            ("Switch theme (dark / light)", Press('t')),
            ("Change the accent", Press('A')),
            ("Help", Press('?')),
            ("Quit", Press('q')),
        ]);
        let query = self.palette.query.trim().to_lowercase();
        all.retain(|(label, _)| label.to_lowercase().contains(&query));
        all
    }

    /// The place of the command picked, among `n`.
    pub(crate) fn picked_command(&self, n: usize) -> usize {
        self.palette.at.min(n.saturating_sub(1))
    }

    /// `key` as it was typed: letters go to the filter, even those that move elsewhere.
    pub(super) fn palette_key(&mut self, key: KeyCode) -> Control {
        let commands = self.commands();
        let at = self.picked_command(commands.len());
        match key {
            KeyCode::Esc => self.modal = None,
            KeyCode::Char(':' | '`') if self.palette.query.is_empty() => self.modal = None,
            KeyCode::Down => self.palette.at = (at + 1).min(commands.len().saturating_sub(1)),
            KeyCode::Up => self.palette.at = at.saturating_sub(1),
            KeyCode::Enter => {
                if let Some((_, command)) = commands.get(at) {
                    return self.run(*command);
                }
            }
            KeyCode::Backspace => {
                self.palette.query.pop();
                self.palette.at = 0;
            }
            KeyCode::Char(c) => {
                self.palette.query.push(c);
                self.palette.at = 0;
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
