//! Speed budgets on 5,000 generated sessions. Only release builds are timed: run with
//! `cargo test --release -p aioptim-core --test perf -- --nocapture`.
//! `AIOPTIM_PERF_TOLERANCE` multiplies the budgets on slower machines.

mod common;

use std::collections::HashSet;
use std::time::{Duration, Instant};

use aioptim_core::{Aioptim, RuleId};
use common::{last_30_days, write, Machine, Transcript};

const SESSIONS: usize = 5000;
const FIRST_SCAN: Duration = Duration::from_secs(30);
const LATER_START: Duration = Duration::from_millis(300);
/// Mostly reading again the sessions shown as evidence, for all 40 projects.
const FINDINGS: Duration = Duration::from_secs(1);

#[test]
fn a_first_scan_and_a_later_start_stay_within_budget() {
    if cfg!(debug_assertions) {
        eprintln!("skipped: only release builds are timed");
        return;
    }
    let tolerance: u32 = std::env::var("AIOPTIM_PERF_TOLERANCE")
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or(1);
    let m = Machine::new();
    let mut bytes = 0;
    // Each project has a long agent file and scripts, and the user has skills.
    let section = |n: usize| {
        let filler = "Read the docs in the folder you work in.\n".repeat(12);
        format!("## Part {n}\n\nRun `cargo xtask p{n}` in `docs/p{n}.md`.\n{filler}\n")
    };
    let agent_file: String = (0..20).map(section).collect();
    for app in 0..40 {
        let dir = m.home.path().join(format!("code/app{app}"));
        write(&dir.join("CLAUDE.md"), &agent_file);
        write(&dir.join("package.json"), r#"{"scripts": {"lint": "x"}}"#);
        write(&dir.join(".git/HEAD"), "");
    }
    for n in 0..30 {
        let skill = format!("---\nname: k{n}\ndescription: Does {n}\n---\n");
        m.write_user(&format!("skills/k{n}/SKILL.md"), &skill);
    }
    for i in 0..SESSIONS {
        let dir = m.home.path().join(format!("code/app{}", i % 40));
        let mut t = Transcript::new(&format!("s{i}"), &dir, (i % 60) as i64);
        for n in 0..10 {
            t.read(&format!("src/big{}.rs", n % 3), 1500)
                .edit(&format!("src/{n}.rs"))
                .bash("cargo test", 5, &"ok line\n".repeat(200));
        }
        t.calls(5);
        bytes += t.text().len();
        if i / 40 % 5 == 4 {
            // A subagent of the session of the same project before it.
            let parent = Transcript::new(&format!("s{}", i - 40), &dir, 1);
            t.save_as_subagent(m.home.path(), &parent);
        } else {
            t.save(m.home.path());
        }
    }
    let start = Instant::now();
    let mut core = Aioptim::open(m.env()).unwrap();
    core.scan(&mut |_| {}).unwrap();
    let first = start.elapsed();
    drop(core);

    let start = Instant::now();
    let mut core = Aioptim::open(m.env()).unwrap();
    core.scan(&mut |_| {}).unwrap();
    let unchanged = start.elapsed();
    let report = core.findings(&last_30_days()).unwrap();
    let later = start.elapsed();
    eprintln!(
        "{SESSIONS} sessions, {} MB: first scan {first:?}, \
         later start {unchanged:?}, with findings {later:?}",
        bytes / 1_000_000
    );
    assert_eq!(report.projects.len(), 40);
    let found: HashSet<RuleId> = report.findings().map(|f| f.rule).collect();
    for rule in [RuleId::Sprawl, RuleId::UnusedSkill, RuleId::CostlySubagent] {
        assert!(found.contains(&rule), "{rule:?} was not timed");
    }
    assert!(first < FIRST_SCAN * tolerance, "first scan took {first:?}");
    assert!(
        unchanged < LATER_START * tolerance,
        "a later start took {unchanged:?}"
    );
    assert!(
        later - unchanged < FINDINGS * tolerance,
        "findings took {:?}",
        later - unchanged
    );
}
