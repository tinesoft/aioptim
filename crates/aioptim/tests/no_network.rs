//! aioptim uses the network only for `aioptim prices update` and `aioptim retro`, after a yes. Every
//! other command runs, and succeeds, in a network namespace that has no network at all, not even
//! loopback.
//!
//! Where unprivileged namespaces are blocked (Ubuntu's AppArmor restriction), the test skips,
//! except on CI (`CI` set), where it fails: CI must run it (`.github/workflows/ci.yml` lifts the
//! restriction).

#![cfg(target_os = "linux")]

mod common;

use std::process::Command;

use common::Machine;

#[test]
fn every_command_that_asks_nothing_runs_without_a_network() {
    let works = Command::new("unshare")
        .args(["-rn", "true"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !works {
        assert!(
            std::env::var_os("CI").is_none(),
            "`unshare -rn` must work on CI"
        );
        eprintln!("skipped: `unshare -rn` can't make a network namespace here");
        return;
    }
    let m = Machine::with_findings();
    for args in [
        &["--since", "all"][..],
        &["findings", "--json"],
        &["sources"],
        &["report", ".", "--evidence"],
        &["prices"],
        &["--help"],
        &["--version"],
    ] {
        let mut all = vec!["-rn", env!("CARGO_BIN_EXE_aioptim")];
        all.extend(args);
        let out = m.command("unshare", &all).output().unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
