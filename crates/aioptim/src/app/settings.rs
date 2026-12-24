//! The settings screen: each row is a list of values, saved in `config.toml` as soon as one is
//! picked.

use aioptim_core::{HarnessId, OpenOn};

use super::{App, Modal, Tone};
use crate::runner::RUNNERS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Setting {
    Window,
    MinSessions,
    Payment,
    Retro,
    Prices,
    OpenOn,
}

pub(crate) const SETTINGS: [Setting; 6] = [
    Setting::Window,
    Setting::MinSessions,
    Setting::Payment,
    Setting::Retro,
    Setting::Prices,
    Setting::OpenOn,
];

const WINDOWS: [Option<u32>; 4] = [Some(30), Some(7), Some(90), None];
const MIN_SESSIONS: [u32; 4] = [1, 2, 3, 5];

/// The values offered, and the one from the file when it is another.
fn offered<T: Copy + PartialEq>(all: &[T], current: T) -> (Vec<T>, usize) {
    let mut all = all.to_vec();
    if !all.contains(&current) {
        all.push(current);
    }
    let at = all.iter().position(|v| *v == current).unwrap_or(0);
    (all, at)
}

/// The value after `current`, around the end.
pub(super) fn next<T: Copy + PartialEq>(all: &[T], current: T) -> T {
    let at = all.iter().position(|v| *v == current).unwrap_or(0);
    all[(at + 1) % all.len()]
}

impl Setting {
    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            Setting::Window => ("Look back", "How much history the findings use."),
            Setting::MinSessions => (
                "Show a finding after",
                "One very costly session always shows.",
            ),
            Setting::Payment => ("How you pay", "Set for each harness in config.toml."),
            Setting::Retro => ("Retro runs with", "Only used when you start a retro."),
            Setting::Prices => ("Prices", "The only download, and only when you ask."),
            Setting::OpenOn => ("Open on", "The first screen."),
        }
    }
}

impl App {
    /// The values of a setting, and the place of the one in use.
    pub(crate) fn choices(&self, setting: Setting) -> (Vec<String>, usize) {
        let c = &self.config;
        match setting {
            Setting::Window => {
                let (all, at) = offered(&WINDOWS, c.since_days);
                let name = |n: &Option<u32>| match n {
                    Some(1) => "1 day".to_owned(),
                    Some(n) => format!("{n} days"),
                    None => "everything".to_owned(),
                };
                (all.iter().map(name).collect(), at)
            }
            Setting::MinSessions => {
                let (all, at) = offered(&MIN_SESSIONS, c.min_sessions);
                let name = |n: &u32| crate::text::plural(*n, "session");
                (all.iter().map(name).collect(), at)
            }
            Setting::Payment => {
                let mut all = vec!["API prices".into(), "subscription, hide dollars".into()];
                if let Some(mixed) = &self.mixed {
                    let codes: Vec<_> = mixed.iter().map(|h| h.code()).collect();
                    all.push(format!("subscription for {}", codes.join(", ")));
                }
                let at = match () {
                    () if c.subscriptions.is_empty() => 0,
                    () if c.all_subscriptions() => 1,
                    () => 2,
                };
                (all, at)
            }
            Setting::Retro => {
                let mut all = vec!["ask each time".to_owned()];
                all.extend(RUNNERS.iter().map(|h| h.info().name.to_owned()));
                let at = RUNNERS.iter().position(|h| Some(*h) == c.retro_with);
                (all, at.map_or(0, |at| at + 1))
            }
            Setting::Prices => {
                let bundled = aioptim_core::Prices::bundled().date == self.prices_date;
                let from = if bundled { "bundled" } else { "downloaded" };
                let now = format!("{from} · {}", self.prices_date);
                (vec![now, "update now…".into()], 0)
            }
            Setting::OpenOn => {
                let (all, at) = offered(OpenOn::ALL, c.open_on);
                (all.iter().map(|v| v.name().to_owned()).collect(), at)
            }
        }
    }

    /// The value after or before the one in use.
    pub(super) fn change(&mut self, forward: bool) {
        let (all, at) = self.choices(SETTINGS[self.setting]);
        if !all.is_empty() {
            let step = if forward { 1 } else { all.len() - 1 };
            self.choose((at + step) % all.len());
        }
    }

    /// Picks a value of the selected setting.
    pub(super) fn choose(&mut self, value: usize) {
        let before = self.config.clone();
        match SETTINGS[self.setting] {
            Setting::Window => {
                self.config.since_days = offered(&WINDOWS, before.since_days).0[value];
            }
            Setting::MinSessions => {
                self.config.min_sessions = offered(&MIN_SESSIONS, before.min_sessions).0[value];
            }
            Setting::Payment => {
                self.config.subscriptions = match value {
                    0 => vec![],
                    1 => HarnessId::all().iter().map(|h| h.id).collect(),
                    _ => self.mixed.clone().unwrap_or_default(),
                };
                self.dollars = true;
            }
            Setting::Retro => {
                self.config.retro_with = value.checked_sub(1).map(|at| RUNNERS[at]);
            }
            Setting::Prices if value == 1 => self.modal = Some(Modal::Prices),
            Setting::Prices => {}
            Setting::OpenOn => self.config.open_on = OpenOn::ALL[value],
        }
        if self.config == before {
            return;
        }
        if !self.save() {
            self.config = before;
            return;
        }
        if !matches!(SETTINGS[self.setting], Setting::OpenOn | Setting::Retro) {
            self.load();
        }
    }

    /// Whether the settings could be written; when not, it says so.
    pub(super) fn save(&mut self) -> bool {
        match self.config.save(&self.env) {
            Ok(()) => true,
            Err(e) => {
                self.say(format!("not saved · {e}"), Tone::Warn);
                false
            }
        }
    }
}
