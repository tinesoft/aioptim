//! Aider's chat history: where it is found, and what its lines give the findings.

mod common;

use aioptim_core::{Aioptim, Env, HarnessId, RuleId, SourceReport, Tier};
use common::aider::{History, FILE, MODEL};
use common::{last_30_days, write, Machine};

fn aider(env: Env) -> SourceReport {
    let mut core = Aioptim::open(env).unwrap();
    core.scan(&mut |_| {}).unwrap();
    let mut all = core.sources().unwrap().into_iter();
    all.find(|s| s.harness == HarnessId::Aid).unwrap()
}

/// The sessions found when aioptim runs in the test's project.
fn read(m: &Machine, history: &History) -> aioptim_core::Report {
    history.save(&m.project());
    let mut core = Aioptim::open(m.env().with_cwd(m.project())).unwrap();
    core.scan(&mut |_| {}).unwrap();
    core.findings(&last_30_days()).unwrap()
}

fn one() -> History {
    let mut h = History::default();
    h.start(0).prompt("please").say("ok");
    h
}

#[test]
fn it_is_found_from_a_folder_inside_the_project() {
    let m = Machine::new();
    one().save(&m.project());
    let found = aider(m.env().with_cwd(m.project().join("src/deep")));
    assert_eq!((found.supported, found.tier), (true, Tier::Tokens));
    assert_eq!(found.sessions, 1);
    assert_eq!(found.stores, [m.project().join(FILE)]);
}

#[test]
fn it_is_found_where_another_harness_worked_and_nowhere_else() {
    let m = Machine::new();
    one().save(&m.project());
    // Finding this one would take a search of the whole home.
    one().save(&m.home.path().join("code/other"));
    assert_eq!(aider(m.env()).sessions, 0);
    m.session("s1").calls(1).save(m.home.path());
    // In the scan that reads the other session too.
    assert_eq!(aider(m.env()).sessions, 1);
    // Aider is known to work in the project now, so what it adds is seen.
    let mut h = one();
    h.start(60).prompt("more").say("ok").save(&m.project());
    assert_eq!(aider(m.env()).sessions, 2);
}

#[test]
fn a_history_the_user_moved_is_found() {
    let m = Machine::new();
    let shared = m.home.path().join("notes/aider.md");
    write(&shared, one().text());
    let mut vars = vec![(
        "AIOPTIM_HOME".to_owned(),
        m.data.path().display().to_string(),
    )];
    let env = |vars: &[(String, String)]| {
        let home = m.home.path().to_path_buf();
        Env::new(home.clone(), home, vars.to_vec())
    };
    assert_eq!(aider(env(&vars)).sessions, 0);
    let name = "AIDER_CHAT_HISTORY_FILE".to_owned();
    vars.push((name, shared.display().to_string()));
    assert_eq!(aider(env(&vars)).sessions, 1);
    // Or in Aider's config.
    let m = Machine::new();
    write(&m.home.path().join("notes/aider.md"), one().text());
    let config = "# mine\nchat-history-file: \"~/notes/aider.md\"  # shared\n";
    write(&m.home.path().join(".aider.conf.yml"), config);
    assert_eq!(aider(m.env()).sessions, 1);
}

#[test]
fn each_start_with_a_reply_is_a_session() {
    let m = Machine::new();
    let mut h = History::default();
    // Aider can start twice in a row, and be left without a word.
    h.start(0).start(0).prompt("first\nof two lines").say("ok");
    h.start(5).start(10).prompt("second");
    h.say("```\n# aider chat started at some time\n# Another title\n```");
    let p = read(&m, &h).projects.remove(0);
    assert_eq!(p.path, m.project().display().to_string());
    assert_eq!(p.sessions, 2);
    // Windows ends its lines in its own way.
    let m = Machine::new();
    write(&m.project().join(FILE), &h.text().replace('\n', "\r\n"));
    let found = aider(m.env().with_cwd(m.project()));
    assert_eq!((found.sessions, found.problems.len()), (2, 0));
}

#[test]
fn the_tokens_of_each_message_are_read() {
    let tokens = |line: &str| {
        let m = Machine::new();
        m.price(MODEL);
        let mut h = History::default();
        h.start(0).prompt("please").reply("ok").note(line);
        read(&m, &h).projects.remove(0).tokens
    };
    // An output is worth 10, a write 2 and a cached one 0.1.
    let line = "Tokens: 11k sent, 2.0k received. Cost: $0.06 message, $0.06 session.";
    assert_eq!(tokens(line), Some(31_000));
    assert_eq!(tokens("Tokens: 1,500 sent, 50 received."), Some(2000));
    // The cached ones are in what was sent, except where there are more of them.
    let line = "Tokens: 11k sent, 2.0k cache write, 5.0k cache hit, 100 received.";
    assert_eq!(tokens(line), Some(9500));
    let line = "Tokens: 500 sent, 10k cache hit, 100 received.";
    assert_eq!(tokens(line), Some(2500));
}

#[test]
fn a_reply_cut_short_in_a_change_keeps_its_tokens() {
    let m = Machine::new();
    m.price(MODEL);
    let mut h = History::default();
    h.start(0).prompt("please");
    h.say("a.rs\n```\n<<<<<<< SEARCH\none").say("ok");
    let p = read(&m, &h).projects.remove(0);
    assert_eq!(p.tokens, Some(62_000));
}

#[test]
fn an_edit_that_undoes_another_is_seen() {
    let m = Machine::new();
    let mut h = History::default();
    for start in [0, 60] {
        h.start(start).prompt("please");
        for (old, new) in [
            ("one", "two"),
            ("two", "one"),
            ("one", "two"),
            ("two", "one"),
        ] {
            h.edit("src/a.rs", old, new);
        }
    }
    let report = read(&m, &h);
    let mut reverts = report.findings().filter(|f| f.rule == RuleId::EditRevert);
    let f = reverts.next().unwrap();
    assert_eq!(f.evidence[0].label, "2 reverts");
    assert!(f.title.contains("src/a.rs"), "{}", f.title);
}

#[test]
fn what_the_user_says_again_is_a_correction_and_a_title_is_not() {
    let m = Machine::new();
    let mut h = History::default();
    for start in [0, 60] {
        h.start(start).prompt("please").say("ok");
        h.prompt("/ask No, use tabs instead of spaces").say("ok");
        // The model's own titles look like a prompt, and commands aren't one.
        h.say("#### Never use pnpm instead of npm\n\nok");
        h.prompt("/run never use yarn instead of npm").say("ok");
    }
    let report = read(&m, &h);
    let said: Vec<_> = report
        .findings()
        .filter(|f| f.rule == RuleId::RepeatedCorrection)
        .collect();
    assert_eq!(said.len(), 1, "{said:#?}");
    assert!(format!("{:?}", said[0]).contains("use tabs instead of spaces"));
}
