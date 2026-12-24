//! The read-only guarantee: a scan and a report never write to a session store or a project.

mod common;

use std::fs;
use std::path::Path;

use aioptim_core::HarnessId;
use common::opencode::{database, root, Chat};
use common::rollout::Rollout;
use common::{output, snapshot, Machine};
use serde_json::json;

fn set_read_only(root: &Path, read_only: bool) {
    if root.is_dir() {
        for entry in fs::read_dir(root).unwrap() {
            set_read_only(&entry.unwrap().path(), read_only);
        }
    }
    let mut perms = fs::metadata(root).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(read_only);
    fs::set_permissions(root, perms).unwrap();
}

#[test]
fn stores_and_projects_stay_untouched() {
    let m = Machine::new();
    m.write("CLAUDE.md", "See `docs/gone.md`.\n");
    m.twice(|t| {
        t.read("a.rs", 5000)
            .read("a.rs", 5000)
            .read("a.rs", 5000)
            .calls(1);
    });
    let home = m.home.path();
    for n in [1, 2] {
        let mut r = Rollout::new(n, &m.project());
        for _ in 0..3 {
            r.exec("cat b.rs", 0, 1, &output(5000));
        }
        r.calls(1);
        if n == 1 {
            r.save(home);
        } else {
            r.save_archived(home);
        }
    }
    // Open during the scan, as a running opencode keeps it: the sessions are in its `-wal` file.
    let db = database(home);
    for id in ["ses_a", "ses_b"] {
        let mut chat = Chat::new(id, &m.project());
        for _ in 0..3 {
            chat.read("c.rs", json!({}), &output(5000), json!({}));
        }
        chat.calls(1).save_v2(&db, true);
    }
    assert!(root(home).join("opencode.db-wal").metadata().unwrap().len() > 0);
    set_read_only(home, true);
    let before = snapshot(home);
    let report = m.only();
    let after = snapshot(home);
    set_read_only(home, false); // so the temp dir can be removed
                                // One re-read in each harness, and the dead path.
    assert_eq!(report.findings.len(), 4);
    assert_eq!(
        report.harnesses,
        [HarnessId::Cla, HarnessId::Cdx, HarnessId::Opc]
    );
    assert!(before == after, "something under the home changed");
}
