//! The read-only guarantee: a scan and a report never write to a session store or a project.

mod common;

use std::fs;
use std::path::Path;

use common::{snapshot, Machine};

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
    set_read_only(home, true);
    let before = snapshot(home);
    let findings = m.only().findings.len();
    let after = snapshot(home);
    set_read_only(home, false); // so the temp dir can be removed
    assert_eq!(findings, 2);
    assert!(before == after, "something under the home changed");
}
