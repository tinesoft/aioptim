//! `aioptim fix` and `aioptim undo`: both show a diff first, and write only after a yes.

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;

use aioptim_core::Env;
use chrono::{DateTime, TimeZone, Utc};
use common::{write, Machine, Transcript};

const LINE: &str = "`src/app.rs`: search it for the part you need, then read only those lines.";

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap()
}

fn env(m: &Machine) -> Env {
    let home = m.home.path().to_path_buf();
    let data = m.data.path().display().to_string();
    let vars = [("AIOPTIM_HOME", data), ("NO_COLOR", "1".to_owned())];
    Env::new(home.clone(), home, vars.map(|(k, v)| (k.to_owned(), v)))
}

fn agent_file(m: &Machine) -> PathBuf {
    m.project().join("CLAUDE.md")
}

/// The id of the finding of this rule.
fn id(m: &Machine, rule: &str) -> String {
    let out = m.ok(&["findings", "--since", "all", "--json"]);
    let found = out
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .find(|f| f["rule"] == rule);
    found.unwrap()["id"].as_str().unwrap().to_owned()
}

fn fix(m: &Machine, id: &str, input: &mut dyn BufRead) -> (bool, String) {
    let mut out = vec![];
    let done = aioptim::fix(env(m), id, now(), input, &mut out);
    let error = done.as_ref().err().map(|e| e.to_string());
    let shown = String::from_utf8(out).unwrap() + &error.unwrap_or_default();
    (done.is_ok(), shown)
}

fn undo(m: &Machine, id: &str, answer: &str) -> (bool, String) {
    let mut out = vec![];
    let done = aioptim::undo(env(m), id, &mut answer.as_bytes(), &mut out);
    let error = done.as_ref().err().map(|e| e.to_string());
    let shown = String::from_utf8(out).unwrap() + &error.unwrap_or_default();
    (done.is_ok(), shown)
}

#[test]
fn neither_runs_without_a_terminal() {
    let m = Machine::with_findings();
    let id = id(&m, "re-read");
    let before = fs::read(agent_file(&m)).unwrap();
    for command in ["fix", "undo"] {
        let out = m.run(&[command, &id]);
        assert_eq!(out.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&out.stderr).contains("needs a terminal"));
    }
    assert_eq!(fs::read(agent_file(&m)).unwrap(), before);
}

#[test]
fn only_a_yes_writes_the_fix_and_only_a_yes_undoes_it() {
    let m = Machine::with_findings();
    let id = id(&m, "re-read");
    let text = m.ok(&["findings", "--since", "all"]);
    assert!(text.contains(&format!("aioptim fix {id}")), "{text}");
    let read = || fs::read_to_string(agent_file(&m)).unwrap();
    let before = read();
    for no in ["", "\n", "n\n"] {
        let (ok, shown) = fix(&m, &id, &mut no.as_bytes());
        assert!(ok && shown.contains("Nothing written."), "{shown}");
        assert!(shown.contains(&format!("+ {LINE}")), "{shown}");
        assert!(shown.contains("CLAUDE.md") && shown.contains("tokens a session"));
        assert_eq!(read(), before);
    }
    let (ok, shown) = fix(&m, &id, &mut &b"y\n"[..]);
    assert!(
        ok && shown.contains(&format!("aioptim undo {id}")),
        "{shown}"
    );
    assert!(read().contains(LINE));

    let list = m.ok(&["undo"]);
    assert!(list.contains(&id) && list.contains("too early"), "{list}");
    let text = m.ok(&["findings", "--since", "all"]);
    assert!(!text.contains("Stop re-reading"), "{text}");
    assert!(text.contains("1 finding has a fix applied"), "{text}");
    let (ok, shown) = fix(&m, &id, &mut &b"y\n"[..]);
    assert!(!ok && shown.contains("already applied"), "{shown}");

    let (ok, shown) = undo(&m, &id, "n\n");
    assert!(ok && shown.contains(&format!("- {LINE}")), "{shown}");
    assert!(read().contains(LINE));
    assert!(undo(&m, &id, "y\n").0);
    assert_eq!(read(), before);
    assert!(m.ok(&["undo"]).contains("No fix is applied."));
}

/// Changes a file just before it answers the first question.
struct Meanwhile<F: FnMut()>(Option<F>, &'static [u8]);

impl<F: FnMut()> Read for Meanwhile<F> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some(mut change) = self.0.take() {
            change();
        }
        self.1.read(buf)
    }
}

#[test]
fn a_file_that_changes_during_the_question_is_shown_again() {
    let m = Machine::with_findings();
    let id = id(&m, "re-read");
    let file = agent_file(&m);
    let edit = || write(&file, "# New\n");
    let mut input = BufReader::new(Meanwhile(Some(edit), b"y\nn\n"));
    let (ok, shown) = fix(&m, &id, &mut input);
    assert!(ok, "{shown}");
    assert!(shown.contains("CLAUDE.md has changed since"), "{shown}");
    assert_eq!(shown.matches(&format!("+ {LINE}")).count(), 2, "{shown}");
    assert_eq!(fs::read_to_string(&file).unwrap(), "# New\n");
}

/// Changes a file before each yes.
struct Restless(PathBuf, usize);

impl Read for Restless {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.1 += 1;
        write(&self.0, &format!("# {}\n", self.1));
        (&b"y\n"[..]).read(buf)
    }
}

#[test]
fn a_file_that_keeps_changing_is_given_up() {
    let m = Machine::with_findings();
    let id = id(&m, "re-read");
    let mut input = BufReader::with_capacity(2, Restless(agent_file(&m), 0));
    let (ok, shown) = fix(&m, &id, &mut input);
    assert!(!ok && shown.contains("5 times in a row"), "{shown}");

    write(&agent_file(&m), "# Shop\n");
    assert!(fix(&m, &id, &mut &b"y\n"[..]).0);
    let mut input = BufReader::with_capacity(2, Restless(agent_file(&m), 0));
    let mut out = vec![];
    let failed = aioptim::undo(env(&m), &id, &mut input, &mut out).unwrap_err();
    assert!(failed.to_string().contains("5 times in a row"), "{failed}");
}

#[test]
fn a_brief_is_printed_and_a_habit_is_marked_as_done() {
    let m = Machine::new();
    for id in ["s1", "s2"] {
        let mut t = Transcript::new(id, &m.project(), 1);
        let text = serde_json::json!([{"type": "text", "text": "ok"}]);
        t.call_with((0, 10, 0, 50_000), text.clone()).wait(30);
        t.model("claude-sonnet-5-6")
            .call_with((0, 10, 0, 51_000), text);
        for _ in 0..3 {
            t.fail("make db", 1, "error: no database");
        }
        t.calls(1).save(m.home.path());
    }
    let (ok, shown) = fix(&m, &id(&m, "retry-loop"), &mut &b"y\n"[..]);
    assert!(
        ok && shown.contains("Copy this to your coding agent"),
        "{shown}"
    );
    assert!(m.ok(&["undo"]).contains("No fix is applied."));

    let habit = id(&m, "cache-break");
    let (ok, shown) = fix(&m, &habit, &mut &b"y\n"[..]);
    assert!(ok && shown.contains("Mark it as done?"), "{shown}");
    assert!(m.ok(&["undo"]).contains(&habit));
    assert!(undo(&m, &habit, "y\n").0);
}

#[test]
fn an_unknown_id_is_an_error() {
    let m = Machine::with_findings();
    let (ok, shown) = fix(&m, "nope", &mut &b"y\n"[..]);
    assert!(
        !ok && shown.contains("no finding is called nope"),
        "{shown}"
    );
    let (ok, shown) = undo(&m, "nope", "y\n");
    assert!(
        !ok && shown.contains("no applied fix is called nope"),
        "{shown}"
    );
}
