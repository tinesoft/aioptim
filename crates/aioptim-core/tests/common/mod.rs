//! Shared helpers for tests that drive `aioptim-core` on a fake home.
#![allow(dead_code, unused_imports)]

pub mod aider;
pub mod antigravity;
pub mod cline;
pub mod continue_dev;
pub mod copilot_cli;
pub mod copilot_vscode;
pub mod cursor;
pub mod devin;
pub mod droid;
pub mod goose;
pub mod grok;
pub mod kiro;
pub mod opencode;
pub mod qwen;
pub mod rollout;
pub mod task;
pub mod transcript;
pub mod vibe;
pub mod zed;

use std::path::{Path, PathBuf};

use aioptim_core::{
    Aioptim, Env, Filter, Finding, HarnessId, ProjectReport, Report, RuleId, SourceReport,
};
use chrono::Duration;
use tempfile::TempDir;
pub use transcript::{now, output, write, Transcript};

/// A folder as VS Code writes it: `file:///code/shop`, or `file:///c%3A/code/shop` on Windows.
pub fn uri(folder: &Path) -> String {
    let path = folder.display().to_string().replace('\\', "/");
    match path.split_once(':') {
        Some((drive, rest)) if drive.len() == 1 => {
            format!("file:///{}%3A{rest}", drive.to_lowercase())
        }
        _ => format!("file://{path}"),
    }
}

/// An empty machine: a home with one project folder, and an empty `AIOPTIM_HOME`.
pub struct Machine {
    pub home: TempDir,
    pub data: TempDir,
}

impl Machine {
    pub fn new() -> Self {
        let m = Machine {
            home: TempDir::new().unwrap(),
            data: TempDir::new().unwrap(),
        };
        std::fs::create_dir_all(m.project()).unwrap();
        m
    }

    pub fn project(&self) -> PathBuf {
        self.home.path().join("code/shop")
    }

    pub fn session(&self, id: &str) -> Transcript {
        Transcript::new(id, &self.project(), 1)
    }

    /// Two sessions built the same way, which is enough for a finding.
    pub fn twice(&self, build: impl Fn(&mut Transcript)) {
        for id in ["s1", "s2"] {
            let mut t = self.session(id);
            build(&mut t);
            t.save(self.home.path());
        }
    }

    /// `n` sessions built the same way.
    pub fn times(&self, n: usize, build: impl Fn(&mut Transcript)) {
        for i in 1..=n {
            let mut t = self.session(&format!("s{i}"));
            build(&mut t);
            t.save(self.home.path());
        }
    }

    pub fn write(&self, file: &str, text: &str) {
        write(&self.project().join(file), text);
    }

    /// A file in the user's own `.claude` folder.
    pub fn write_user(&self, file: &str, text: &str) {
        write(&self.home.path().join(".claude").join(file), text);
    }

    pub fn config(&self, text: &str) {
        write(&self.data.path().join("config.toml"), text);
    }

    /// Prices for `model` that show every kind of token in the total: a cached one is worth 0.1
    /// fresh ones, a cache write 2, an output 10.
    pub fn price(&self, model: &str) {
        self.config(&format!(
            "[prices.\"{model}\"]\ninput = 1.0\noutput = 10.0\ncache_read = 0.1\ncache_write = 2.0\n"
        ));
    }

    /// What `aioptim sources` says of one harness.
    pub fn source(&self, harness: HarnessId) -> SourceReport {
        let mut all = self.open().sources().unwrap().into_iter();
        all.find(|s| s.harness == harness).unwrap()
    }

    pub fn env(&self) -> Env {
        Env::new(
            self.home.path().to_path_buf(),
            self.home.path().join(".local/share"),
            [(
                "AIOPTIM_HOME".to_owned(),
                self.data.path().display().to_string(),
            )],
        )
    }

    pub fn open(&self) -> Aioptim {
        let mut core = Aioptim::open(self.env()).unwrap();
        core.scan(&mut |_| {}).unwrap();
        core
    }

    pub fn report(&self) -> Report {
        self.open().findings(&last_30_days()).unwrap()
    }

    /// The report of the only project.
    pub fn only(&self) -> ProjectReport {
        let mut projects = self.report().projects;
        assert_eq!(projects.len(), 1, "{projects:#?}");
        projects.remove(0)
    }

    pub fn findings(&self, rule: RuleId) -> Vec<Finding> {
        self.report()
            .findings()
            .filter(|f| f.rule == rule)
            .cloned()
            .collect()
    }

    /// The only finding of this rule.
    pub fn finding(&self, rule: RuleId) -> Finding {
        let mut all = self.findings(rule);
        assert_eq!(all.len(), 1, "{all:#?}");
        all.remove(0)
    }
}

pub fn last_30_days() -> Filter {
    Filter {
        since: Some(now() - Duration::days(30)),
        min_sessions: 2,
        ..Filter::default()
    }
}

/// Every file and folder under `root`: its size, time and contents.
pub fn snapshot(root: &Path) -> Vec<(PathBuf, std::time::SystemTime, Vec<u8>)> {
    let mut out = vec![];
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        let meta = std::fs::symlink_metadata(&path).unwrap();
        let mut bytes = vec![];
        if meta.is_dir() {
            stack.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
        } else {
            bytes = std::fs::read(&path).unwrap();
        }
        out.push((path, meta.modified().unwrap(), bytes));
    }
    out.sort();
    out
}
