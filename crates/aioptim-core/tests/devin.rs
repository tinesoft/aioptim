//! Devin's session database: what its messages give the findings.

mod common;

use aioptim_core::{Aioptim, Env, HarnessId, RuleId, Tier};
use common::devin::{database, open, Chat, MODEL};
use common::{output, Machine};
use serde_json::json;

fn twice(m: &Machine, build: impl Fn(&mut Chat)) {
    let db = database(m.home.path());
    for id in ["a", "b"] {
        let mut chat = Chat::new(id, &m.project());
        build(&mut chat);
        chat.save(&db);
    }
}

#[test]
fn every_request_counts_once_wherever_it_is() {
    let m = Machine::new();
    m.price(MODEL);
    let db = database(m.home.path());
    let mut chat = Chat::new("a", &m.project());
    // A retry is a second message of the same request.
    let first = chat.response("gpt-5-5-high", json!([]));
    chat.aside(first.clone()).add(first);
    // One the user went back from, or a subagent's.
    let other = chat.response(MODEL, json!([]));
    chat.aside(other);
    chat.say().save(&db);
    let mut hidden = Chat::new("h", &m.project());
    hidden.hidden = true;
    hidden.say().save(&db);
    // 1,000 fresh, 1,000 cached, 1,000 written and 1,000 out, three times.
    let p = m.only();
    assert_eq!(p.path, m.project().display().to_string());
    assert_eq!((p.sessions, p.tokens), (1, Some(12_000)));
    let devin = m.source(HarnessId::Dvn);
    assert_eq!((devin.supported, devin.tier), (true, Tier::Tokens));
}

#[test]
fn reading_the_same_file_again_is_a_re_read() {
    let m = Machine::new();
    twice(&m, |c| {
        let file = m.project().join("src/a.rs");
        for _ in 0..3 {
            c.tool("read", json!({"file_path": file}), &output(5000));
            // An edit in between is a reason to read again.
            c.tool("read", json!({"file_path": "b.rs"}), &output(5000));
            let edit = json!({"file_path": "b.rs", "old_string": "a", "new_string": "b"});
            c.tool("edit", edit, "done");
        }
        c.say();
    });
    let f = m.finding(RuleId::ReRead);
    assert_eq!(f.title, "Stop re-reading src/a.rs");
    assert_eq!(f.evidence[0].label, "read 3×");
    assert!(f.evidence[0].title.as_ref().unwrap().starts_with("Talk "));
}

#[test]
fn a_compaction_makes_no_re_read() {
    let m = Machine::new();
    twice(&m, |c| {
        for _ in 0..3 {
            c.tool("read", json!({"file_path": "a.rs"}), &output(5000));
            let summary = c.response("compactor", json!([]));
            c.aside(summary);
        }
        c.say();
    });
    assert_eq!(m.only().sessions, 2);
    assert!(m.findings(RuleId::ReRead).is_empty());
}

#[test]
fn undone_edits_and_mcp_tools_are_seen() {
    let m = Machine::new();
    twice(&m, |c| {
        for (old, new) in [
            ("one", "two"),
            ("two", "one"),
            ("one", "two"),
            ("two", "one"),
        ] {
            let edit = json!({"file_path": "a.rs", "old_string": old, "new_string": new});
            c.tool("edit", edit, "done");
        }
        c.tool("mcp__docs__get", json!({}), &output(12_000)).say();
    });
    assert_eq!(m.finding(RuleId::EditRevert).evidence[0].label, "2 reverts");
    let f = m.finding(RuleId::BigOutput);
    assert_eq!(f.title, "Shorten the output of `mcp__docs__get`");
}

#[test]
fn only_what_the_user_wrote_is_a_prompt() {
    let m = Machine::new();
    twice(&m, |c| {
        c.say().prompt("No, use tabs instead of spaces").say();
        let own = json!({"role": "user", "content": "Never use pnpm instead of npm",
            "metadata": {"is_user_input": null}});
        c.add(own).say();
    });
    let said = m.finding(RuleId::RepeatedCorrection);
    assert!(format!("{said:?}").contains("use tabs instead of spaces"));
}

#[test]
fn a_message_that_cant_be_read_is_counted() {
    let m = Machine::new();
    let mut chat = Chat::new("a", &m.project());
    chat.say()
        .say()
        .garble()
        .say()
        .save(&database(m.home.path()));
    let devin = m.source(HarnessId::Dvn);
    assert_eq!(devin.sessions, 1);
    assert!(devin.problems[0].starts_with("1 unreadable record"));
}

#[test]
fn a_store_elsewhere_is_found() {
    let m = Machine::new();
    let moved = m.home.path().join("scratch");
    let save = |id: &str, path: &str| {
        let mut chat = Chat::new(id, &m.project());
        chat.say().save(&open(&moved.join(path)));
    };
    save("a", "sessions.db");
    // The air-gapped build keeps its own.
    save("b", "data/devin/cli-federal/sessions.db");
    let vars = [
        ("AIOPTIM_HOME", m.data.path().to_path_buf()),
        ("DEVIN_SESSIONS_DIR", moved.clone()),
        ("XDG_DATA_HOME", moved.join("data")),
    ];
    let vars = vars.map(|(name, path)| (name.to_owned(), path.display().to_string()));
    let home = m.home.path().to_path_buf();
    let mut core = Aioptim::open(Env::new(home.clone(), home, vars)).unwrap();
    core.scan(&mut |_| {}).unwrap();
    let mut all = core.sources().unwrap().into_iter();
    let devin = all.find(|s| s.harness == HarnessId::Dvn).unwrap();
    assert_eq!((devin.sessions, devin.stores.len()), (2, 2));
}
