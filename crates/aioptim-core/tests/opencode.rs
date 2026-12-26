//! opencode stores: what each generation of them gives the findings.

mod common;

use aioptim_core::{Aioptim, Env, HarnessId, RuleId, SourceReport};
use common::opencode::{database, root, Chat, MODEL};
use common::{last_30_days, output, Machine};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy)]
enum Store {
    Json,
    V1,
    V2,
    V2Split,
}

const STORES: [Store; 4] = [Store::Json, Store::V1, Store::V2, Store::V2Split];

fn save(m: &Machine, store: Store, chat: &Chat) {
    match store {
        Store::Json => chat.save_json(m.home.path()),
        Store::V1 => chat.save_v1(&database(m.home.path())),
        Store::V2 => chat.save_v2(&database(m.home.path()), false),
        Store::V2Split => chat.save_v2(&database(m.home.path()), true),
    }
}

/// Two sessions built the same way, in each kind of store.
fn everywhere(build: impl Fn(&mut Chat), check: impl Fn(&Machine, Store)) {
    for store in STORES {
        let m = Machine::new();
        for id in ["ses_a", "ses_b"] {
            let mut chat = Chat::new(id, &m.project());
            build(&mut chat);
            save(&m, store, &chat);
        }
        check(&m, store);
    }
}

fn source(core: &Aioptim) -> SourceReport {
    let mut all = core.sources().unwrap().into_iter();
    all.find(|s| s.harness == HarnessId::Opc).unwrap()
}

#[test]
fn tokens_are_those_opencode_was_billed_for() {
    for store in STORES {
        let m = Machine::new();
        m.config(&format!(
            "[prices.\"{MODEL}\"]\ninput = 1.0\noutput = 10.0\ncache_read = 0.1\ncache_write = 2.0\n"
        ));
        let mut chat = Chat::new("ses_a", &m.project());
        chat.call((1000, 100, 50, 10_000, 500));
        chat.failed(json!({"name": "APIError", "data": {"message": "no", "statusCode": 500}}));
        chat.compaction();
        save(&m, store, &chat);
        // 1,000 + 1,500 for the answer and its reasoning + 1,000 + 1,000. The summary: 5,000 + 10,000.
        assert_eq!(m.only().tokens, Some(4500 + 15_000), "{store:?}");
    }
}

#[test]
fn the_same_lines_read_again_are_a_re_read() {
    everywhere(
        |c| {
            c.read(
                "src/a.rs",
                json!({}),
                &output(5000),
                json!({"truncated": false}),
            );
            for _ in 0..2 {
                let input = json!({"offset": 10, "limit": 40});
                c.read("src/a.rs", input, &output(1000), json!({"truncated": true}));
            }
            c.calls(1);
        },
        |m, store| {
            let f = m.finding(RuleId::ReRead);
            assert_eq!(f.title, "Stop re-reading src/a.rs", "{store:?}");
            assert_eq!(f.evidence[0].label, "read 3×");
            assert!(f.evidence[0].title.as_ref().unwrap().starts_with("Chat "));
        },
    );
}

#[test]
fn a_read_that_was_cut_does_not_cover_the_rest_of_the_file() {
    let cut = |c: &mut Chat, file: &str, first: &str, meta: Value| {
        c.read(file, json!({}), first, meta);
        for _ in 0..2 {
            let input = json!({"offset": 2001, "limit": 100});
            c.read(file, input, &output(1000), json!({"truncated": true}));
        }
    };
    everywhere(
        |c| {
            let text = output(5000);
            let next = format!("{text}\n[Output truncated. Continue reading with offset: 2001]");
            cut(c, "v2.rs", &next, json!({"truncated": true}));
            let beyond = format!("{text}\n(Use 'offset' parameter to read beyond line 2000)");
            cut(c, "old.rs", &beyond, json!({"truncated": true}));
            let display = json!({"lineStart": 1, "lineEnd": 2000, "totalLines": 5000});
            cut(
                c,
                "v1.rs",
                &text,
                json!({"truncated": true, "display": display}),
            );
            // An edit in between is a reason to read again.
            for _ in 0..3 {
                c.read("b.rs", json!({}), &text, json!({})).edit("b.rs");
            }
            c.calls(1);
        },
        |m, store| assert!(m.findings(RuleId::ReRead).is_empty(), "{store:?}"),
    );
}

#[test]
fn a_command_that_exits_with_an_error_has_failed() {
    everywhere(
        |c| {
            for _ in 0..3 {
                c.bash("make e2e", 2, 1, "error: connection refused");
                let refused = "The user rejected permission to use this specific tool call.";
                c.tool(
                    "bash",
                    1,
                    json!({"status": "error", "input": {"command": "make x"}, "error": refused}),
                );
            }
            c.calls(1);
        },
        |m, store| {
            let f = m.finding(RuleId::RetryLoop);
            assert_eq!(f.title, "Fix what makes `make e2e` fail", "{store:?}");
            assert!(f.why.contains("connection refused"), "{}", f.why);
        },
    );
}

#[test]
fn a_slow_command_is_timed() {
    everywhere(
        |c| {
            for _ in 0..3 {
                c.bash("cargo test", 0, 90, "ok");
                c.tool(
                    "bash",
                    90,
                    json!({"input": {"command": "npm run dev"}, "output": "started",
                        "metadata": {"status": "running"}}),
                );
            }
        },
        |m, store| {
            let f = m.finding(RuleId::SlowCommand);
            assert_eq!(f.title, "Run less with `cargo test`", "{store:?}");
            assert_eq!(f.evidence[0].label, "ran 3×, 90s each");
        },
    );
}

#[test]
fn a_big_result_is_found() {
    everywhere(
        |c| {
            c.tool(
                "webfetch",
                1,
                json!({"input": {"url": "https://example.com"}, "output": output(12_000)}),
            );
            c.calls(1);
        },
        |m, store| {
            let f = m.finding(RuleId::BigOutput);
            assert_eq!(f.fix.text, "Fetch a smaller page.", "{store:?}");
        },
    );
}

#[test]
fn a_cache_lost_after_a_limit_or_a_compaction_is_no_break() {
    let big = (0, 100, 0, 100_000, 1000);
    let lost = (0, 100, 0, 0, 100_000);
    everywhere(
        |c| {
            c.call(big).call(lost);
        },
        |m, store| assert_eq!(m.findings(RuleId::CacheBreak).len(), 1, "{store:?}"),
    );
    everywhere(
        |c| {
            c.call(big);
            c.failed(json!({"name": "APIError", "type": "provider.quota",
                "data": {"message": "limit", "statusCode": 429}}));
            c.call(lost).call(big).compaction().call(lost);
        },
        |m, store| assert!(m.findings(RuleId::CacheBreak).is_empty(), "{store:?}"),
    );
    // As opencode 2.6.7 records it for a free model.
    everywhere(
        |c| {
            c.call(big);
            c.failed(json!({"type": "provider.free-limit", "status": 429,
                "message": "Free usage limit reached."}));
            c.call(lost);
        },
        |m, store| assert!(m.findings(RuleId::CacheBreak).is_empty(), "{store:?}"),
    );
}

#[test]
fn a_session_kept_by_every_generation_counts_once() {
    let m = Machine::new();
    let mut chat = Chat::new("ses_a", &m.project());
    chat.calls(3);
    chat.save_json(m.home.path());
    let first = m.only();
    assert_eq!(first.sessions, 1);
    // Each upgrade copies the sessions, and leaves the old ones where they are.
    let db = database(m.home.path());
    chat.save_v1(&db);
    assert_eq!(m.only().tokens, first.tokens);
    chat.save_v2(&db, true);
    chat.calls(3);
    chat.save_v2(&db, true);
    let last = m.only();
    assert_eq!(last.sessions, 1);
    assert_eq!(last.tokens, first.tokens.map(|t| t * 2));
}

#[test]
fn a_fork_counts_the_copied_tokens_once() {
    let m = Machine::new();
    let mut chat = Chat::new("ses_a", &m.project());
    chat.calls(3);
    let mut fork = chat.fork("ses_b");
    fork.calls(1);
    let db = database(m.home.path());
    chat.save_v1(&db);
    let alone = m.only().tokens.unwrap();
    fork.save_v1(&db);
    let p = m.only();
    assert_eq!((p.sessions, p.tokens), (2, Some(alone / 3 * 4)));
}

#[test]
fn a_subagent_counts_with_its_parent() {
    let m = Machine::new();
    let db = database(m.home.path());
    let mut parent = Chat::new("ses_a", &m.project());
    parent.calls(1).save_v2(&db, true);
    let mut child = Chat::new("ses_b", &m.project());
    child.parent = Some("ses_a".to_owned());
    child.calls(1).save_v2(&db, true);
    assert_eq!(m.only().sessions, 1);
}

#[test]
fn a_changed_database_is_read_again_as_a_whole() {
    let m = Machine::new();
    let looping = |id: &str| {
        let mut chat = Chat::new(id, &m.project());
        for _ in 0..3 {
            chat.read("a.rs", json!({}), &output(5000), json!({}));
        }
        chat.calls(1);
        chat
    };
    // Left open, so every write stays in the `-wal` file, as with a running opencode.
    let db = database(m.home.path());
    for id in ["ses_a", "ses_b"] {
        looping(id).save_v1(&db);
    }
    let mut core = Aioptim::open(m.env()).unwrap();
    let scan = |core: &mut Aioptim| core.scan(&mut |_| {}).unwrap().read;
    let report = |core: &Aioptim| core.findings(&last_30_days()).unwrap().projects.remove(0);
    assert_eq!(scan(&mut core), 1);
    assert_eq!(scan(&mut core), 0, "nothing changed");
    let two = report(&core);
    assert_eq!((two.sessions, two.findings[0].sessions), (2, 2));

    looping("ses_c").save_v1(&db);
    assert_eq!(scan(&mut core), 1);
    let three = report(&core);
    assert_eq!((three.sessions, three.findings[0].sessions), (3, 3));
    assert_eq!(three.tokens, two.tokens.map(|t| t / 2 * 3));

    // Numbers outlive a session that opencode deletes; what it said does not.
    db.execute_batch(
        "DELETE FROM session WHERE id = 'ses_c'; DELETE FROM message WHERE session_id = 'ses_c'",
    )
    .unwrap();
    assert_eq!(scan(&mut core), 1);
    let after = report(&core);
    assert_eq!((after.sessions, after.tokens), (3, three.tokens));
    assert_eq!(after.findings[0].evidence.len(), 2);
    assert!(
        !m.data.path().join("snapshots").exists(),
        "a copy was left behind"
    );
}

/// A scan that was killed leaves its copy of the sessions, which nothing else would delete.
#[cfg(unix)]
#[test]
fn a_copy_left_by_a_killed_scan_is_deleted() {
    let m = Machine::new();
    let copies = m.data.path().join("snapshots");
    let (old, new) = (copies.join("snapshot-old"), copies.join("snapshot-new"));
    for dir in [&old, &new] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("opencode.db"), "text").unwrap();
    }
    let yesterday = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
    let dir = std::fs::File::open(&old).unwrap();
    dir.set_modified(yesterday).unwrap();
    m.open();
    assert!(!old.exists());
    assert!(new.exists(), "another aioptim may be reading it");
}

#[test]
fn a_database_named_in_the_environment_is_read() {
    let m = Machine::new();
    let path = m.home.path().join("elsewhere.db");
    let chat = |id: &str| {
        let mut chat = Chat::new(id, &m.project());
        chat.calls(1);
        chat
    };
    chat("ses_a").save_v2(&rusqlite::Connection::open(&path).unwrap(), true);
    chat("ses_b").save_v2(&database(m.home.path()), true);
    let vars = [("AIOPTIM_HOME", m.data.path()), ("OPENCODE_DB", &path)]
        .map(|(k, v)| (k.to_owned(), v.display().to_string()));
    let env = Env::new(m.home.path().into(), m.home.path().join("x"), vars);
    let mut core = Aioptim::open(env).unwrap();
    core.scan(&mut |_| {}).unwrap();
    let opc = source(&core);
    assert_eq!(opc.sessions, 2);
    assert_eq!(opc.stores, [root(m.home.path()), path]);
}

#[test]
fn every_channel_is_read_and_unknown_tables_are_reported() {
    let m = Machine::new();
    let db = database(m.home.path());
    Chat::new("ses_a", &m.project()).calls(1).save_v1(&db);
    db.execute(
        "INSERT INTO message VALUES ('bad', 'ses_a', 1, 1, '{no')",
        [],
    )
    .unwrap();
    drop(db);
    let other = root(m.home.path()).join("opencode-next.db");
    let next = rusqlite::Connection::open(other).unwrap();
    next.execute_batch("CREATE TABLE talks (id TEXT)").unwrap();
    drop(next);
    let opc = source(&m.open());
    assert_eq!((opc.supported, opc.sessions), (true, 1));
    assert_eq!(opc.stores, [root(m.home.path())]);
    assert_eq!(opc.problems.len(), 2, "{:?}", opc.problems);
    assert_eq!(opc.problems[0], "unknown format: no session tables");
    assert!(opc.problems[1].starts_with("1 unreadable record (bad: "));
}

fn reads_again(c: &mut Chat, pruned: bool) {
    let shown = json!({"truncated": false});
    for _ in 0..3 {
        c.read("src/a.rs", json!({}), &output(5000), shown.clone());
        if pruned {
            c.prune_last();
        }
    }
    c.calls(1);
}

#[test]
fn a_result_that_opencode_dropped_may_be_read_again() {
    for store in [Store::V1, Store::Json] {
        for (pruned, findings) in [(false, 1), (true, 0)] {
            let m = Machine::new();
            for id in ["ses_a", "ses_b"] {
                let mut chat = Chat::new(id, &m.project());
                reads_again(&mut chat, pruned);
                save(&m, store, &chat);
            }
            let found = m.findings(RuleId::ReRead).len();
            assert_eq!(found, findings, "{store:?}, pruned: {pruned}");
        }
    }
}

#[test]
fn a_context_billed_as_fresh_input_after_a_pause_is_a_cache_gap() {
    everywhere(
        |c| {
            c.call((50_000, 100, 0, 0, 0));
            c.wait(301).prompt("and now?");
            c.call((51_000, 100, 0, 0, 0));
        },
        |m, store| {
            let f = m.finding(RuleId::CacheGap);
            let label = "1×, 50k tokens written again";
            assert_eq!(f.evidence[0].label, label, "{store:?}");
        },
    );
}

#[test]
fn a_big_result_of_an_mcp_tool_is_not_told_to_go_to_a_file() {
    everywhere(
        |c| {
            let state = json!({"input": {}, "output": output(12_000), "metadata": {}});
            c.tool("figma_get_file", 1, state).calls(1);
        },
        |m, store| {
            let f = m.finding(RuleId::BigOutput);
            assert!(f.possible.is_some(), "{store:?}");
            assert_eq!(f.fix.text, "Ask for less in each call.");
        },
    );
}
