//! Cursor's stores: the editor's database, and the chats of its CLI and of the renamed app.

mod common;

use aioptim_core::{Aioptim, HarnessId, RuleId, SourceReport};
use common::cursor::{app, database, user, Chat, Composer, MODEL};
use common::{now, output, write, Machine};
use rusqlite::params;
use serde_json::json;

fn source(core: &Aioptim) -> SourceReport {
    let mut all = core.sources().unwrap().into_iter();
    all.find(|s| s.harness == HarnessId::Cur).unwrap()
}

/// Two chats of the editor built the same way, with their bubbles listed in each of the two ways.
fn composers(build: impl Fn(&Machine, &mut Composer)) -> Machine {
    let m = Machine::new();
    let db = database(m.home.path());
    for (id, split) in [("a", false), ("b", true)] {
        let mut c = Composer::new(id, &m.project());
        build(&m, &mut c);
        c.save(&db, split);
    }
    m
}

/// Two chats built the same way: one of the CLI and one of the app.
fn chats(build: impl Fn(&Machine, &mut Chat)) -> Machine {
    let m = Machine::new();
    let chat = |id: &str| {
        let mut c = Chat::new(id, &m.project());
        build(&m, &mut c);
        c
    };
    chat("cli").save_cli(m.home.path());
    chat("app").save_app(m.home.path());
    m
}

#[test]
fn the_editor_counts_the_tokens_it_recorded() {
    let m = Machine::new();
    m.config(&format!(
        "[prices.\"{MODEL}\"]\ninput = 1.0\noutput = 10.0\ncache_read = 0.1\ncache_write = 2.0\n"
    ));
    let mut c = Composer::new("a", &m.project());
    c.say(1000, 100).say(500, 50).say(0, 0);
    c.save(&database(m.home.path()), false);
    let p = m.only();
    assert_eq!(p.path, m.project().display().to_string());
    assert_eq!((p.sessions, p.tokens), (1, Some(2000 + 1000)));
}

#[test]
fn a_chat_without_tokens_shows_none() {
    let m = chats(|_, c| {
        c.say();
    });
    let p = m.only();
    assert_eq!((p.sessions, p.tokens), (2, None));
    let zeros = composers(|_, c| {
        c.say(0, 0);
    });
    assert_eq!((zeros.only().sessions, zeros.only().tokens), (2, None));
}

#[test]
fn a_file_read_again_is_a_re_read() {
    let editor = composers(|m, c| {
        for _ in 0..3 {
            c.read(&m.project().join("src/a.rs"), &output(5000));
        }
        c.say(0, 0);
    });
    let other = chats(|m, c| {
        for _ in 0..3 {
            c.read(&m.project().join("src/a.rs"), &output(5000));
        }
        c.say();
    });
    for m in [editor, other] {
        let f = m.finding(RuleId::ReRead);
        assert_eq!(f.title, "Stop re-reading src/a.rs");
        assert_eq!(f.evidence.len(), 2);
        assert!(f.evidence[0].title.as_ref().unwrap().starts_with("Chat "));
    }
}

#[test]
fn other_lines_of_a_file_are_no_re_read() {
    let m = composers(|m, c| {
        let file = m.project().join("a.rs");
        for from in [1, 101, 201] {
            let lines = json!({"targetFile": file, "offset": from, "limit": 100});
            let text = json!({"contents": output(5000), "totalLinesInFile": 400});
            c.tool("read_file_v2", lines, text, json!({}));
        }
        c.say(0, 0);
    });
    assert!(m.findings(RuleId::ReRead).is_empty());
}

#[test]
fn a_command_that_exits_with_an_error_has_failed() {
    let editor = composers(|_, c| {
        for _ in 0..3 {
            c.shell("make e2e", 2, 1, "error: connection refused");
            // The user said no.
            let refused = json!({"additionalData": {"status": "rejected"}});
            let ask = json!({"command": "make x"});
            c.tool(
                "run_terminal_command_v2",
                ask,
                json!({"error": "skipped"}),
                refused,
            );
        }
        c.say(0, 0);
    });
    let other = chats(|_, c| {
        for _ in 0..3 {
            c.shell("make e2e", 2, 1, "error: connection refused");
            let refused = json!({"isError": true, "output": {"rejected": {"reason": "no"}}});
            c.tool(
                "Shell",
                json!({"command": "make x"}),
                "User skipped this",
                refused,
            );
        }
        c.say();
    });
    for m in [editor, other] {
        let f = m.finding(RuleId::RetryLoop);
        assert_eq!(f.title, "Fix what makes `make e2e` fail");
        assert!(f.why.contains("connection refused"), "{}", f.why);
    }
}

#[test]
fn the_time_of_a_command_leaves_out_the_wait_for_the_user() {
    let slow = |seconds| {
        let editor = composers(|_, c| {
            for _ in 0..3 {
                c.shell("make e2e", 0, seconds, "ok");
            }
            c.say(0, 0);
        });
        let other = chats(|_, c| {
            for _ in 0..3 {
                c.shell("make e2e", 0, seconds, "ok");
            }
            c.say();
        });
        [editor, other].map(|m| m.findings(RuleId::SlowCommand).len())
    };
    // The editor's commands also wait a minute.
    assert_eq!(slow(30), [0, 0]);
    assert_eq!(slow(90), [1, 1]);
}

#[test]
fn a_change_taken_back_is_seen_by_the_files_before_and_after() {
    let editor = composers(|m, c| {
        let file = json!({"relativeWorkspacePath": m.project().join("a.rs")});
        for (before, after) in [("1", "2"), ("2", "1"), ("1", "2"), ("2", "1")] {
            let names = json!({"beforeContentId": before, "afterContentId": after});
            c.tool("edit_file_v2", file.clone(), names, json!({}));
        }
        c.say(0, 0);
    });
    let other = chats(|m, c| {
        let file = m.project().join("a.rs");
        for (old, new) in [
            ("one", "two"),
            ("two", "one"),
            ("one", "two"),
            ("two", "one"),
        ] {
            let args = json!({"path": file, "old_string": old, "new_string": new});
            c.tool("StrReplace", args, "ok", json!({"isError": false}));
        }
        c.say();
    });
    for m in [editor, other] {
        assert_eq!(m.findings(RuleId::EditRevert).len(), 1);
    }
}

#[test]
fn only_what_the_user_typed_counts_as_said() {
    let said = "No, don't mock the postgres database in tests.";
    let editor = composers(|_, c| {
        c.say(0, 0).prompt(said).say(0, 0);
        // Cursor passes on the end of a command as a prompt, without a model.
        c.bubble(
            1,
            json!({"text": "Don't touch the terraform state of staging."}),
        );
        c.say(0, 0);
    });
    let other = chats(|_, c| {
        c.say().prompt(said, 1).say();
        c.messages.push(json!({"role": "user",
            "content": "<user_info>Don't touch the terraform state of staging.</user_info>"}));
        c.say();
    });
    for m in [editor, other] {
        let f = m.finding(RuleId::RepeatedCorrection);
        assert!(
            f.title.contains("mock the postgres database"),
            "{}",
            f.title
        );
    }
}

#[test]
fn searches_that_find_nothing_are_counted() {
    let editor = composers(|_, c| {
        for n in 0..5 {
            let found = json!({"additionalData": {"totalFiles": 0, "totalMatches": 0}});
            let ask = json!({"pattern": format!("Invoice{n}")});
            c.tool("ripgrep_raw_search", ask, json!(null), found);
        }
        c.say(0, 0);
    });
    let other = chats(|_, c| {
        for n in 0..5 {
            let found = json!({"output": {"success": {"files": [], "totalFiles": 0}}});
            c.tool(
                "Glob",
                json!({"glob_pattern": format!("Invoice{n}*")}),
                "",
                found,
            );
        }
        c.say();
    });
    for m in [editor, other] {
        assert_eq!(m.findings(RuleId::EmptySearch).len(), 1);
    }
}

#[test]
fn an_older_chat_belongs_to_the_folder_of_its_window() {
    let m = Machine::new();
    let db = database(m.home.path());
    db.execute_batch(
        "CREATE TABLE composerHeaders (composerId TEXT PRIMARY KEY, workspaceId TEXT);
         INSERT INTO composerHeaders VALUES ('a', 'w1'), ('b', 'w2'), ('c', 'w3');",
    )
    .unwrap();
    let uri = m
        .project()
        .display()
        .to_string()
        .replace("shop", "my%20shop");
    let remote = "vscode-remote://ssh-remote%2Bbox/srv/api";
    for (id, window) in [
        ("w1", json!({"folder": format!("file://{uri}")})),
        ("w2", json!({"folder": remote})),
        (
            "w3",
            json!({"workspace": "file:///srv/all/my.code-workspace"}),
        ),
    ] {
        let file = user(m.home.path()).join(format!("workspaceStorage/{id}/workspace.json"));
        write(&file, &window.to_string());
    }
    for id in ["a", "b", "c"] {
        let mut c = Composer::new(id, &m.project());
        c.about["workspaceIdentifier"] = json!(null);
        c.say(0, 0).save(&db, false);
    }
    let mut paths: Vec<String> = m.report().projects.into_iter().map(|p| p.path).collect();
    paths.sort();
    let shop = m.project().with_file_name("my shop").display().to_string();
    let mut expected = [shop, "/srv/all".to_owned(), "/srv/api".to_owned()];
    expected.sort();
    assert_eq!(paths, expected);
}

#[test]
fn a_subagent_counts_with_its_parent() {
    let m = Machine::new();
    let db = database(m.home.path());
    Composer::new("a", &m.project()).say(0, 0).save(&db, false);
    let mut child = Composer::new("b", &m.project());
    child.about["subagentInfo"] = json!({"parentComposerId": "a", "subagentTypeName": "explore"});
    child.say(0, 0).save(&db, false);
    assert_eq!(m.only().sessions, 1);

    let m = Machine::new();
    for id in ["a", "b"] {
        Chat::new(id, &m.project()).say().save_app(m.home.path());
    }
    let shared = common::opencode::open(&app(m.home.path()).join("data.sqlite"));
    let parent = json!({"parent": {"parentSessionId": "a", "parentToolCallId": "t"}});
    shared
        .execute_batch("CREATE TABLE ItemTable (key TEXT UNIQUE, value BLOB)")
        .unwrap();
    shared
        .execute(
            "INSERT INTO ItemTable VALUES ('agentHostDaemon:execConfig:b', ?1)",
            [parent.to_string()],
        )
        .unwrap();
    assert_eq!(m.only().sessions, 1);
}

/// The renamed app copied the older chats: what was said before is still in the editor's database.
#[test]
fn a_chat_copied_into_the_app_counts_once() {
    let m = Machine::new();
    let db = database(m.home.path());
    for id in ["a", "b"] {
        let mut old = Composer::new(id, &m.project());
        let mut new = Chat::new(id, &m.project());
        for _ in 0..3 {
            old.read(&m.project().join("a.rs"), &output(5000));
            new.read(&m.project().join("a.rs"), &output(5000));
        }
        old.say(0, 0).save(&db, false);
        new.say().prompt("go on", 120);
        for _ in 0..3 {
            new.read(&m.project().join("b.rs"), &output(5000));
        }
        let copied = (now() - chrono::Duration::hours(23)).timestamp_millis();
        let copied = json!({"migratedAtMs": copied}).to_string();
        new.say()
            .save_app(m.home.path())
            .execute(
                "INSERT INTO ItemTable VALUES ('agentHost:legacyMigration', ?1)",
                params![copied],
            )
            .unwrap();
    }
    let p = m.only();
    assert_eq!(p.sessions, 2);
    let mut titles: Vec<_> = p.findings.iter().map(|f| f.title.as_str()).collect();
    titles.sort();
    assert_eq!(titles, ["Stop re-reading a.rs", "Stop re-reading b.rs"]);
    assert!(p.findings.iter().all(|f| f.evidence.len() == 2));
}

#[test]
fn messages_kept_after_a_summary_count_once() {
    let m = chats(|m, c| {
        for n in 0..2 {
            c.read(&m.project().join("a.rs"), &output(5000));
            if n == 0 {
                let kept = c.messages.clone();
                c.messages
                    .push(json!({"role": "user", "content": "We did it.",
                    "providerOptions": {"cursor": {"isSummary": true}}}));
                c.messages.extend(kept);
            }
        }
        c.read(&m.project().join("a.rs"), &output(5000)).say();
    });
    assert!(m.findings(RuleId::ReRead).is_empty());
}

#[test]
fn what_cannot_be_read_is_reported() {
    let m = Machine::new();
    let db = database(m.home.path());
    Composer::new("a", &m.project()).say(0, 0).save(&db, false);
    db.execute_batch("INSERT INTO cursorDiskKV VALUES ('composerData:b', '{')")
        .unwrap();
    let cur = source(&m.open());
    assert_eq!(cur.sessions, 1);
    assert_eq!(
        cur.stores,
        [user(m.home.path()).join("globalStorage/state.vscdb")]
    );
    assert!(cur.problems[0].starts_with("1 unreadable record (b: "));
}

#[test]
fn a_database_too_large_to_copy_is_skipped_and_keeps_its_numbers() {
    let mut m = Machine::new();
    // No clone reaches another disk, even where this one makes them.
    if cfg!(target_os = "linux") {
        m.data = tempfile::TempDir::new_in("/dev/shm").unwrap();
    }
    let db = database(m.home.path());
    Composer::new("a", &m.project()).say(0, 0).save(&db, false);
    drop(db);
    assert_eq!(source(&m.open()).problems, [""; 0]);

    // Sparse: it takes no space on the disk.
    let path = user(m.home.path()).join("globalStorage/state.vscdb");
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_len(3 << 30).unwrap();
    let cloned = reflink_copy::reflink(&path, m.data.path().join("clone")).is_ok();
    let cur = source(&m.open());
    assert_eq!(cur.sessions, 1);
    if cloned {
        // This disk makes a clone at once, whatever the size.
        assert_eq!(cur.problems, [""; 0]);
    } else {
        assert_eq!(
            cur.problems,
            ["skipped: 3.0 GB is too large to copy (at most 2 GB)"]
        );
    }
    assert!(!m.data.path().join("snapshots").exists());
}
