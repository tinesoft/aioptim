//! Runs the real `aioptim` binary on a fake machine.
#![allow(dead_code)]

#[path = "../../../aioptim-core/tests/common/transcript.rs"]
pub mod transcript;
pub mod tui;

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use tempfile::TempDir;
pub use transcript::{write, Transcript};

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

    /// Two sessions that read `src/app.rs` three times, and an agent file with a dead path.
    pub fn with_findings() -> Self {
        let m = Machine::new();
        write(
            &m.project().join("CLAUDE.md"),
            "Setup: `docs/setup.md`.\nMain: `src/main.rs`\n",
        );
        write(&m.project().join("crates/app/main.rs"), "");
        for id in ["s1", "s2"] {
            let mut t = Transcript::new(id, &m.project(), 1);
            for _ in 0..3 {
                t.read("src/app.rs", 5000);
            }
            t.calls(2).save(m.home.path());
        }
        m
    }

    /// `program args…` with only the variables a clean machine has.
    pub fn command(&self, program: &str, args: &[&str]) -> Command {
        let mut c = Command::new(program);
        c.args(args)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.home.path())
            .env("USERPROFILE", self.home.path())
            .env("AIOPTIM_HOME", self.data.path())
            .env("TZ", "UTC")
            .current_dir(self.project())
            .stdin(Stdio::null());
        // Windows programs don't start without it.
        if let Ok(root) = std::env::var("SystemRoot") {
            c.env("SystemRoot", root);
        }
        c
    }

    pub fn run(&self, args: &[&str]) -> Output {
        self.command(env!("CARGO_BIN_EXE_aioptim"), args)
            .output()
            .unwrap()
    }

    /// The output of a run that must succeed.
    pub fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
}
