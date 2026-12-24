//! Colours, only on a terminal and never with `NO_COLOR`.

use std::io::IsTerminal;

use aioptim_core::Env;

#[derive(Clone, Copy)]
pub(crate) struct Style {
    on: bool,
}

impl Style {
    pub fn detect(env: &Env) -> Style {
        Style {
            on: std::io::stdout().is_terminal()
                && env.var("NO_COLOR").is_none()
                && env.var("TERM") != Some("dumb"),
        }
    }

    fn paint(self, code: &str, text: &str) -> String {
        if self.on {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_owned()
        }
    }

    pub fn bold(self, t: &str) -> String {
        self.paint("1", t)
    }
    pub fn dim(self, t: &str) -> String {
        self.paint("2", t)
    }
    /// The accent, amber.
    pub fn accent(self, t: &str) -> String {
        self.paint("33", t)
    }
    pub fn good(self, t: &str) -> String {
        self.paint("32", t)
    }
    pub fn bad(self, t: &str) -> String {
        self.paint("31", t)
    }
}
