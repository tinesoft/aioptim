//! Where the tokens went, which sessions wasted the most, and the settings the terminal UI writes.

mod common;

use aioptim_core::{Accent, Activity, Config, HarnessId, OpenOn, ThemeMode};
use chrono::{Duration, Local};
use common::{last_30_days, now, Machine, Transcript};

#[test]
fn spend_adds_up_by_day_project_and_harness() {
    let m = Machine::new();
    let other = m.home.path().join("code/api");
    let mut t = Transcript::new("s1", &m.project(), 3);
    // 1,000 fresh tokens; the next day 3,000.
    t.call_with((1000, 0, 0, 0), serde_json::json!([]));
    t.wait(24 * 3600)
        .call_with((3000, 0, 0, 0), serde_json::json!([]));
    t.save(m.home.path());
    let mut t = Transcript::new("s2", &other, 2);
    t.call_with((6000, 0, 0, 0), serde_json::json!([]));
    t.save(m.home.path());

    let spend = m.open().spend(&last_30_days()).unwrap();
    let day = |ago| {
        (now() - Duration::days(ago))
            .with_timezone(&Local)
            .date_naive()
    };
    assert_eq!(spend.days, [(day(3), 1000), (day(2), 9000)]);
    assert_eq!(spend.tokens, Some(10_000));
    let projects: Vec<_> = spend
        .projects
        .iter()
        .map(|p| (p.path.rsplit(['/', '\\']).next().unwrap(), p.tokens))
        .collect();
    assert_eq!(projects, [("api", Some(6000)), ("shop", Some(4000))]);
    assert_eq!(spend.harnesses.len(), 1);
    assert_eq!(spend.harnesses[0].harness, HarnessId::Cla);
    assert_eq!(spend.harnesses[0].tokens, Some(10_000));
    assert!(spend.harnesses[0].usd.unwrap() > 0.0);
}

#[test]
fn spend_leaves_out_days_before_the_window() {
    let m = Machine::new();
    let mut t = Transcript::new("s1", &m.project(), 40);
    t.call_with((1000, 0, 0, 0), serde_json::json!([]));
    t.wait(38 * 24 * 3600)
        .call_with((3000, 0, 0, 0), serde_json::json!([]));
    t.save(m.home.path());
    let spend = m.open().spend(&last_30_days()).unwrap();
    assert_eq!(spend.tokens, Some(3000));
}

#[test]
fn a_subscription_has_no_dollars() {
    let m = Machine::new();
    m.config("subscriptions = \"all\"\n");
    m.session("s1").calls(2).save(m.home.path());
    let spend = m.open().spend(&last_30_days()).unwrap();
    assert!(spend.harnesses[0].tokens.is_some());
    assert_eq!(spend.harnesses[0].usd, None);
}

#[test]
fn sessions_come_with_what_they_wasted_and_what_happened() {
    let m = Machine::new();
    m.twice(|t| {
        t.bash("rg main src", 1, "src/app.rs");
        for _ in 0..3 {
            t.read("src/app.rs", 5000);
        }
        t.edit("src/app.rs");
        t.fail("cargo test", 5, "boom");
        t.bash("cargo test", 5, "ok");
        t.bash("docker compose up -d", 5, "ok");
        t.wait(3600).prompt("and now this").calls(1);
    });
    let mut quiet = m.session("s3");
    quiet.calls(2).save(m.home.path());

    let core = m.open();
    let report = core.findings(&last_30_days()).unwrap();
    let sessions = core.sessions(&last_30_days(), &report, 8).unwrap();
    assert_eq!(sessions.len(), 2, "one that wasted nothing isn't listed");
    let s = &sessions[0];
    assert_eq!(s.title.as_deref(), Some("please do s1"));
    assert_eq!(s.calls, 9);
    assert!(s.tokens.unwrap() > 0);
    assert!((0.05..1.0).contains(&s.avoidable.unwrap()), "{s:?}");
    let finding = report.findings().find(|f| f.id == s.findings[0]).unwrap();
    assert_eq!(finding.title, "Stop re-reading src/app.rs");
    use Activity::*;
    assert_eq!(
        s.steps,
        [Search, Read, Read, Read, Edit, Failed, Test, Other, Idle]
    );
    assert_eq!(core.sessions(&last_30_days(), &report, 1).unwrap().len(), 1);
}

#[test]
fn a_subagent_counts_with_the_session_that_started_it() {
    let m = Machine::new();
    let reads = |t: &mut Transcript| {
        for _ in 0..3 {
            t.read("src/app.rs", 5000);
        }
        t.calls(1);
    };
    for id in ["s1", "s2"] {
        let mut parent = m.session(id);
        parent.calls(1).save(m.home.path());
        let mut sub = m.session(&format!("{id}-sub"));
        reads(&mut sub);
        sub.save_as_subagent(m.home.path(), &parent);
    }
    let core = m.open();
    let report = core.findings(&last_30_days()).unwrap();
    let sessions = core.sessions(&last_30_days(), &report, 8).unwrap();
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions[0].calls, 5);
    assert!(sessions[0]
        .title
        .as_deref()
        .unwrap()
        .starts_with("please do s"));
}

#[test]
fn a_deleted_session_keeps_its_numbers_and_loses_its_title() {
    let m = Machine::new();
    let mut files = vec![];
    for id in ["s1", "s2"] {
        let mut t = m.session(id);
        for _ in 0..if id == "s1" { 6 } else { 3 } {
            t.read("src/app.rs", 5000);
        }
        files.push(t.calls(1).save(m.home.path()));
    }
    let core = m.open();
    std::fs::remove_file(&files[0]).unwrap();
    let report = core.findings(&last_30_days()).unwrap();
    let sessions = core.sessions(&last_30_days(), &report, 8).unwrap();
    assert_eq!(sessions[0].title, None);
    assert!(sessions[0].steps.is_empty());
    assert!(sessions[0].avoidable.unwrap() > sessions[1].avoidable.unwrap());
}

#[test]
fn an_ignored_finding_stays_away() {
    let m = Machine::new();
    m.twice(|t| {
        for _ in 0..3 {
            t.read("src/app.rs", 5000);
        }
        t.calls(1);
    });
    let id = m.only().findings[0].id.clone();
    m.config(&format!("ignored = [\"{id}\"]\n"));
    assert!(m.only().findings.is_empty());
}

#[test]
fn settings_are_saved_without_touching_the_rest_of_the_file() {
    let m = Machine::new();
    m.config(
        "# mine\nmin_sessions = 3 # enough\n\n[prices.\"my-model\"]\ninput = 2.0\noutput = 8.0\n",
    );
    let env = m.env();
    let mut config = Config::read(&env);
    assert_eq!(config.theme, ThemeMode::Dark);
    assert_eq!(config.open_on, OpenOn::Fixes);
    config.since_days = None;
    config.theme = ThemeMode::Light;
    config.accent = Accent::Teal;
    config.open_on = OpenOn::Spend;
    config.subscriptions = HarnessId::all().iter().map(|h| h.id).collect();
    config.ignored = vec!["0123abcd".to_owned()];
    config.save(&env).unwrap();
    let text = std::fs::read_to_string(m.data.path().join("config.toml")).unwrap();
    assert!(
        text.starts_with("# mine\nmin_sessions = 3 # enough\n"),
        "{text}"
    );
    assert!(text.contains("subscriptions = \"all\""), "{text}");
    assert!(text.contains("[prices.\"my-model\"]"), "{text}");
    assert_eq!(Config::read(&env), config);
}

#[test]
fn a_file_that_cannot_be_read_is_not_overwritten() {
    let m = Machine::new();
    m.config("min_sessions = = 3\n");
    let mut config = Config::read(&m.env());
    config.min_sessions = 5;
    assert!(config.save(&m.env()).is_err());
    let text = std::fs::read_to_string(m.data.path().join("config.toml")).unwrap();
    assert_eq!(text, "min_sessions = = 3\n");
}
