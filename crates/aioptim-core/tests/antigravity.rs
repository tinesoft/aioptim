//! Antigravity's conversations: what the steps and the answers give the findings.

mod common;

use aioptim_core::{Aioptim, HarnessId, RuleId, SourceReport};
use common::antigravity::{conversations, num, part, result, usage, Conversation, MODEL};
use common::{output, write, Machine};
use rusqlite::Connection;
use serde_json::json;

fn source(core: &Aioptim) -> SourceReport {
    let mut all = core.sources().unwrap().into_iter();
    all.find(|s| s.harness == HarnessId::Agy).unwrap()
}

/// Two conversations built the same way: one of the CLI and one of the app.
fn twice(build: impl Fn(&Machine, &mut Conversation)) -> Machine {
    let m = Machine::new();
    for (id, app) in [("a", "antigravity-cli"), ("b", "antigravity")] {
        let mut c = Conversation::new(id, &m.project());
        build(&m, &mut c);
        c.save(m.home.path(), app);
    }
    m
}

fn priced(m: &Machine) {
    m.config(&format!(
        "[prices.\"{MODEL}\"]\ninput = 1.0\noutput = 10.0\ncache_read = 0.1\ncache_write = 2.0\n"
    ));
}

#[test]
fn an_answer_counts_what_it_used() {
    let m = Machine::new();
    priced(&m);
    let mut c = Conversation::new("a", &m.project());
    c.say(1000, 100, 4000).say(500, 50, 0);
    c.save(m.home.path(), "antigravity-cli");
    let p = m.only();
    assert_eq!(p.path, m.project().display().to_string());
    // In tokens of fresh input: output costs ten times that, and the cache a tenth.
    assert_eq!((p.sessions, p.tokens), (1, Some(1500 + 1500 + 400)));
}

#[test]
fn failed_attempts_and_summaries_count_too() {
    let m = Machine::new();
    priced(&m);
    let mut c = Conversation::new("a", &m.project());
    let failed = [part(2, usage(300, 0, 0)), num(5, 1)].concat();
    let worked = part(2, usage(1000, 0, 0));
    let model = part(19, format!("{MODEL}-high"));
    let more = [model, part(17, failed), part(17, worked)].concat();
    c.call_by(more, usage(1000, 0, 0));
    c.step(15, 3, vec![], vec![]);
    c.step(23, 3, part(9, usage(20, 0, 0)), vec![]);
    c.save(m.home.path(), "antigravity-cli");
    assert_eq!(m.only().tokens, Some(1000 + 300 + 20));
}

#[test]
fn a_model_known_by_the_name_people_see_is_priced() {
    let m = Machine::new();
    priced(&m);
    let mut c = Conversation::new("a", &m.project());
    let shown = part(21, "Gemini 3.6 Flash (High)");
    c.call_by(
        [part(19, "gemini-pro-default"), shown].concat(),
        usage(0, 100, 0),
    );
    c.step(15, 3, vec![], vec![]);
    c.save(m.home.path(), "antigravity");
    assert_eq!(m.only().tokens, Some(1000));
}

#[test]
fn a_fork_counts_what_it_copied_once() {
    let m = Machine::new();
    priced(&m);
    let mut c = Conversation::new("a", &m.project());
    c.say(1000, 0, 0);
    c.save(m.home.path(), "antigravity-cli");
    c.id = "b".to_owned();
    c.say(500, 0, 0);
    c.save(m.home.path(), "antigravity-cli");
    assert_eq!(m.only().tokens, Some(1500));
}

#[test]
fn a_file_read_again_is_a_re_read() {
    let m = twice(|m, c| {
        for _ in 0..3 {
            c.read(&m.project().join("src/a.rs"), &output(5000));
        }
    });
    let f = m.finding(RuleId::ReRead);
    assert_eq!(f.title, "Stop re-reading src/a.rs");
    assert_eq!(f.evidence.len(), 2);
    assert_eq!(f.evidence[0].title.as_deref(), Some("please"));
}

#[test]
fn other_lines_of_a_file_are_no_re_read() {
    let m = twice(|m, c| {
        for from in [1, 101, 201] {
            let args = json!({"AbsolutePath": m.project().join("a.rs"),
                "StartLine": from, "EndLine": from + 99});
            c.call(usage(0, 0, 0));
            c.tool("view_file", args, 3, result(&output(5000), None), 1);
        }
    });
    assert!(m.findings(RuleId::ReRead).is_empty());
}

#[test]
fn a_command_that_exits_with_an_error_has_failed() {
    let recorded = twice(|_, c| {
        for _ in 0..3 {
            c.shell("make e2e", 2, 1, "error: connection refused");
            // The user stopped it.
            let args = json!({"CommandLine": "make x"});
            c.tool("run_command", args, 6, result("stopped", None), 1);
        }
    });
    let old = twice(|_, c| {
        for _ in 0..3 {
            let step = [part(4, "error: connection refused"), num(6, 2)].concat();
            let args = json!({"CommandLine": "make e2e"});
            c.call(usage(0, 0, 0));
            c.tool("run_command", args, 3, part(28, step), 1);
        }
    });
    let said = twice(|_, c| {
        for _ in 0..3 {
            let text = "Command exited with code 2.\n\nerror: connection refused";
            let args = json!({"CommandLine": "make e2e"});
            c.call(usage(0, 0, 0));
            c.tool("run_command", args, 3, result(text, None), 1);
        }
    });
    for m in [recorded, old, said] {
        let loops = m.findings(RuleId::RetryLoop);
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].title, "Fix what makes `make e2e` fail");
    }
}

#[test]
fn the_time_of_a_command_leaves_out_the_wait_for_the_user() {
    let slow = |seconds| {
        let m = twice(|_, c| {
            for _ in 0..3 {
                c.shell("make e2e", 0, seconds, "ok");
            }
        });
        m.findings(RuleId::SlowCommand).len()
    };
    assert_eq!((slow(30), slow(90)), (0, 1));
}

#[test]
fn a_change_taken_back_is_seen_by_its_texts() {
    let m = twice(|m, c| {
        for (old, new) in [("1", "2"), ("2", "1"), ("1", "2"), ("2", "1")] {
            let args = json!({"Path": m.project().join("a.rs"), "Target": old, "Replacement": new});
            c.call(usage(0, 0, 0));
            c.tool("edit_file", args, 3, result("ok", None), 1);
        }
    });
    assert_eq!(m.findings(RuleId::EditRevert).len(), 1);
}

#[test]
fn a_subagent_is_told_things_by_its_parent_not_by_the_user() {
    let said = "No, don't mock the postgres database in tests.";
    let corrected = |started_by: Vec<u8>| {
        let m = twice(|_, c| {
            c.say(0, 0, 0).prompt(said).say(0, 0, 0);
            c.about.extend(started_by.clone());
        });
        m.findings(RuleId::RepeatedCorrection).len()
    };
    assert_eq!(corrected(vec![]), 1);
    let parent = part(5, "p");
    assert_eq!(
        corrected([parent.clone(), part(8, part(1, "x"))].concat()),
        0
    );
    // The user goes on in a fork.
    assert_eq!(corrected([parent, part(8, num(11, 1))].concat()), 1);
}

#[test]
fn a_conversation_of_acp_has_its_folder_next_to_it() {
    let m = Machine::new();
    let mut c = Conversation::new("a", &m.project());
    c.about.clear();
    let db = c.say(0, 0, 0).save(m.home.path(), "antigravity-acp");
    let meta = json!({"cwd": m.project()});
    write(&db.with_extension("meta"), &meta.to_string());
    assert_eq!(m.only().path, m.project().display().to_string());
}

#[test]
fn what_cannot_be_read_is_reported() {
    let m = Machine::new();
    let mut c = Conversation::new("a", &m.project());
    c.say(0, 0, 0).step(9, 3, vec![], vec![0xff]);
    c.save(m.home.path(), "antigravity");
    let folder = conversations(m.home.path(), "antigravity");
    // Two of an older version, one it has made a database of, and one that was deleted.
    for name in ["a.pb", "b.pb", "c.pb"] {
        write(&folder.join(name), "secret");
    }
    Connection::open(folder.join("d.db")).unwrap();
    let agy = source(&m.open());
    assert_eq!(agy.sessions, 1);
    assert_eq!(agy.stores, [folder]);
    assert_eq!(agy.problems.len(), 2, "{:?}", agy.problems);
    let has = |text: &str| agy.problems.iter().any(|p| p.contains(text));
    assert!(
        has("1 unreadable record (step 2 is no message)"),
        "{:?}",
        agy.problems
    );
    assert!(has("encrypted"));
}
