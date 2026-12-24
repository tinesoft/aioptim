//! Writes Aider's chat history the way it does: see
//! `.scratch/aioptim/research/harness-store-aider.md`. No real session is ever committed.

use std::path::Path;

use chrono::{Duration, Local};

use super::transcript::{now, write};

pub const FILE: &str = ".aider.chat.history.md";
pub const MODEL: &str = "claude-sonnet-5.6";

/// One file, which holds every session of a project.
#[derive(Default)]
pub struct History {
    text: String,
}

impl History {
    /// Aider starts, `minutes` after the same time a day ago.
    pub fn start(&mut self, minutes: i64) -> &mut Self {
        let at = (now() - Duration::days(1) + Duration::minutes(minutes)).with_timezone(&Local);
        let at = at.format("%Y-%m-%d %H:%M:%S");
        self.text
            .push_str(&format!("\n# aider chat started at {at}\n\n"));
        self.note("aider --no-auto-commits")
            .note("Aider v0.86.2")
            .note(&format!("Main model: {MODEL} with diff edit format"))
            .note("Git repo: .git with 12 files")
    }

    /// Aider's own words.
    pub fn note(&mut self, text: &str) -> &mut Self {
        self.text.push_str(&format!("> {text}  \n"));
        self
    }

    pub fn prompt(&mut self, text: &str) -> &mut Self {
        let text = text.replace('\n', "  \n#### ");
        self.text.push_str(&format!("\n#### {text}  \n\n"));
        self
    }

    /// The model's.
    pub fn reply(&mut self, text: &str) -> &mut Self {
        self.text.push_str(&format!("{text}\n\n"));
        self
    }

    /// A reply with its tokens: 11k fresh, 2,000 out.
    pub fn say(&mut self, text: &str) -> &mut Self {
        self.reply(text)
            .note("Tokens: 11k sent, 2.0k received. Cost: $0.06 message, $0.06 session.")
    }

    /// The model changes `old` into `new`, in `file`.
    pub fn edit(&mut self, file: &str, old: &str, new: &str) -> &mut Self {
        self.say(&format!(
            "Let's change it.\n\n{file}\n```rust\n<<<<<<< SEARCH\n{old}\n=======\n{new}\n>>>>>>> REPLACE\n```"
        ))
        .note(&format!("Applied edit to {file}"))
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn save(&self, folder: &Path) {
        write(&folder.join(FILE), &self.text);
    }
}
