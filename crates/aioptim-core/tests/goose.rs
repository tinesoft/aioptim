//! goose's stores: its database, and the files of the versions before it.

mod common;

use aioptim_core::{Aioptim, Env, HarnessId, RuleId, SourceReport};
use common::goose::{database, root, Recipe};
use common::opencode::{open, MODEL};
use common::{output, Machine};
use serde_json::json;

const PRICES: &str = "input = 1.0\noutput = 10.0\ncache_read = 0.1\ncache_write = 2.0\n";

fn source(core: &Aioptim) -> SourceReport {
    let mut all = core.sources().unwrap().into_iter();
    all.find(|s| s.harness == HarnessId::Gse).unwrap()
}

fn priced() -> Machine {
    let m = Machine::new();
    m.config(&format!("[prices.\"{MODEL}\"]\n{PRICES}"));
    m
}

/// Two sessions built the same way.
fn sessions(build: impl Fn(&mut Recipe)) -> Machine {
    let m = Machine::new();
    let db = database(m.home.path());
    for id in ["20261209_1", "20261209_2"] {
        let mut recipe = Recipe::new(id, &m.project());
        build(&mut recipe);
        recipe.save(&db);
    }
    m
}

#[test]
fn each_call_in_the_ledger_counts_the_cache_apart_from_the_input() {
    let m = priced();
    let mut recipe = Recipe::new("a", &m.project());
    recipe
        .carried((500, 0, 0, 0))
        .call((1000, 100, 10_000, 500));
    recipe.save(&database(m.home.path()));
    let p = m.only();
    assert_eq!(p.path, m.project().display().to_string());
    // 1,000 + 1,000 for the answer + 1,000 read + 1,000 written, and what came before the ledger.
    assert_eq!((p.sessions, p.tokens), (1, Some(4000 + 500)));
}

#[test]
fn a_session_from_before_the_ledger_has_the_sum_of_its_tokens() {
    let m = priced();
    let mut recipe = Recipe::new("a", &m.project());
    recipe.call((1000, 100, 10_000, 500));
    recipe.save_without_ledger(&database(m.home.path()));
    assert_eq!(m.only().tokens, Some(4000));
}

#[test]
fn a_file_shown_again_by_a_command_is_a_re_read() {
    let m = sessions(|r| {
        for _ in 0..3 {
            r.shell("cat src/a.rs", 0, &output(5000));
            // An edit in between is a reason to read again.
            r.shell("cat b.rs", 0, &output(5000));
            let edit = json!({"path": "b.rs", "before": "a", "after": "b"});
            let done = json!({"status": "success", "value": {"content": [], "isError": false}});
            r.tool("developer__edit", edit, done);
        }
        r.calls(1);
    });
    let f = m.finding(RuleId::ReRead);
    assert_eq!(f.title, "Stop re-reading src/a.rs");
    assert!(f.evidence[0].title.as_ref().unwrap().starts_with("Talk "));
}

#[test]
fn a_file_viewed_again_with_the_older_editor_tool_is_a_re_read() {
    let m = sessions(|r| {
        for _ in 0..3 {
            let text = json!([{"type": "text", "text": output(5000)}]);
            let shown = json!({"status": "success", "value": {"content": text}});
            let view = json!({"command": "view", "path": m_path("a.rs"), "view_range": [1, 90]});
            r.tool("developer__text_editor", view, shown);
        }
        r.calls(1);
    });
    assert_eq!(m.finding(RuleId::ReRead).title, "Stop re-reading /x/a.rs");
}

fn m_path(file: &str) -> String {
    format!("/x/{file}")
}

#[test]
fn a_command_that_exits_with_an_error_has_failed() {
    let m = sessions(|r| {
        for _ in 0..3 {
            r.shell("make e2e", 2, "error: connection refused");
            let declined =
                "The user has declined to run this tool. DO NOT attempt to call this tool again.";
            let text = json!([{"type": "text", "text": declined}]);
            let refused = json!({"status": "success", "value": {"content": text, "isError": true}});
            r.tool("developer__shell", json!({"command": "make x"}), refused);
        }
        r.calls(1);
    });
    let f = m.finding(RuleId::RetryLoop);
    assert_eq!(f.title, "Fix what makes `make e2e` fail");
    assert!(f.why.contains("connection refused"), "{}", f.why);
}

#[test]
fn a_cache_lost_to_a_compaction_is_no_break() {
    let big = (0, 100, 100_000, 1000);
    let lost = (0, 100, 0, 100_000);
    let m = sessions(|r| {
        r.call(big).call(lost);
    });
    assert_eq!(m.findings(RuleId::CacheBreak).len(), 1);
    let m = sessions(|r| {
        r.call(big).compaction().call(lost);
    });
    assert!(m.findings(RuleId::CacheBreak).is_empty());
}

#[test]
fn a_subagent_counts_with_its_parent_and_hidden_sessions_are_skipped() {
    let m = Machine::new();
    let db = database(m.home.path());
    let save = |id: &str, kind: &'static str, parent: Option<&str>| {
        let mut recipe = Recipe::new(id, &m.project());
        (recipe.kind, recipe.parent) = (kind, parent.map(str::to_owned));
        recipe.calls(1).save(&db);
    };
    save("a", "user", None);
    let one = m.only().tokens.unwrap();
    save("b", "sub_agent", Some("a"));
    save("c", "hidden", None);
    let p = m.only();
    assert_eq!((p.sessions, p.tokens), (1, Some(2 * one)));
}

/// The first run with a database copied the files into it.
#[test]
fn the_older_files_are_read_until_there_is_a_database() {
    let m = Machine::new();
    let mut recipe = Recipe::new("20250901_120000", &m.project());
    recipe.calls(2).save_jsonl(m.home.path());
    let gse = source(&m.open());
    assert_eq!((gse.supported, gse.sessions), (true, 1));
    assert!(m.only().tokens.unwrap() > 0);
    recipe.save(&database(m.home.path()));
    assert_eq!(m.only().sessions, 1);
}

#[test]
fn a_root_named_in_the_environment_is_read_and_unknown_tables_are_reported() {
    let m = Machine::new();
    let elsewhere = m.home.path().join("elsewhere");
    let read = |root: &std::path::Path| {
        let vars = [("AIOPTIM_HOME", m.data.path()), ("GOOSE_PATH_ROOT", root)]
            .map(|(k, v)| (k.to_owned(), v.display().to_string()));
        let env = Env::new(m.home.path().into(), m.home.path().join("x"), vars);
        let mut core = Aioptim::open(env).unwrap();
        core.scan(&mut |_| {}).unwrap();
        source(&core)
    };
    let db = open(&elsewhere.join("data/sessions/sessions.db"));
    db.execute_batch("CREATE TABLE talks (id TEXT)").unwrap();
    let gse = read(&elsewhere);
    assert_eq!(gse.stores, [elsewhere.join("data/sessions")]);
    assert_eq!(gse.problems, ["unknown format: no session tables"]);
    Recipe::new("a", &m.project()).calls(1).save(&db);
    let gse = read(&elsewhere);
    assert_eq!((gse.sessions, gse.problems), (1, vec![]));
    assert!(!root(m.home.path()).exists());
}

#[test]
fn what_the_user_says_and_what_an_edit_replaces_are_read() {
    let change = |old: &str, new: &str| json!({"path": "a.rs", "before": old, "after": new});
    let done = json!({"status": "success", "value": {"content": [], "isError": false}});
    let m = sessions(|r| {
        for _ in 0..2 {
            r.tool("developer__edit", change("one", "two"), done.clone());
            r.tool("developer__edit", change("two", "one"), done.clone());
        }
        r.prompt("No, don't mock the postgres database in tests.")
            .calls(1);
    });
    assert_eq!(m.findings(RuleId::EditRevert).len(), 1);
    let f = m.finding(RuleId::RepeatedCorrection);
    assert!(
        f.title.contains("mock the postgres database"),
        "{}",
        f.title
    );
}
