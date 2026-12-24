//! Speed budgets on 5,000 generated sessions. Only release builds are timed: run with
//! `cargo test --release -p aioptim-core --test perf -- --nocapture`.
//! `AIOPTIM_PERF_TOLERANCE` multiplies the budgets on slower machines.

mod common;

use std::time::{Duration, Instant};

use aioptim_core::Aioptim;
use common::{last_30_days, Machine, Transcript};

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
    for i in 0..SESSIONS {
        let dir = m.home.path().join(format!("code/app{}", i % 40));
        let mut t = Transcript::new(&format!("s{i}"), &dir, (i % 60) as i64);
        for n in 0..10 {
            t.read("src/big.rs", 1500)
                .edit(&format!("src/{n}.rs"))
                .bash("cargo test", 5, &"ok line\n".repeat(200));
        }
        t.calls(5);
        bytes += t.text().len();
        t.save(m.home.path());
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
