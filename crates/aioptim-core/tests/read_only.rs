//! The read-only guarantee: a scan and a report never write to a session store or a project.

mod common;

use std::fs;
use std::path::Path;

use aioptim_core::{HarnessId, RuleId};
use common::aider::History;
use common::antigravity::Conversation;
use common::cline::Talk;
use common::continue_dev;
use common::copilot_cli;
use common::copilot_vscode;
use common::cursor::{self, Composer};
use common::devin;
use common::droid;
use common::goose::{self, Recipe};
use common::grok;
use common::kiro;
use common::opencode::{database, open, root, Chat};
use common::qwen;
use common::rollout::Rollout;
use common::task::{extension, Kind, Task};
use common::vibe;
use common::zed::{self, Thread};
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
    // Kilo Code: one session in its database, and one in the task folders of its old extension.
    let kilo = open(&home.join(".local/share/kilo/kilo.db"));
    let mut chat = Chat::new("ses_k", &m.project());
    let mut task = Task::new(Kind::Kilo, false, "t1", &m.project());
    for _ in 0..3 {
        chat.read("d.rs", json!({}), &output(5000), json!({}));
        task.tool("read_file", json!({"path": "d.rs"}), &output(5000));
    }
    chat.calls(1).save_v1(&kilo);
    task.calls(1).save(&extension(home, "kilocode.kilo-code"));
    // Cline: a session of its CLI, and an older task.
    let mut talk = Talk::new("s1", &m.project());
    let mut task = Task::new(Kind::Cline, true, "t1", &m.project());
    for _ in 0..3 {
        talk.read(json!([{"path": "e.rs"}]), &[&output(5000)]);
        task.tool("read_file", json!({"path": "e.rs"}), &output(5000));
    }
    talk.calls(1).save(&home.join(".cline/data"));
    task.calls(1).save(&home.join(".cline/data"));
    let goose = goose::database(home);
    for id in ["a", "b"] {
        let mut recipe = Recipe::new(id, &m.project());
        for _ in 0..3 {
            recipe.shell("cat f.rs", 0, &output(5000));
        }
        recipe.calls(1).save(&goose);
    }
    let zed = zed::database(home);
    for id in ["a", "b"] {
        let mut thread = Thread::new(id, &m.project());
        for _ in 0..3 {
            thread.read("shop/g.rs", &output(5000));
        }
        thread.calls(1).save(&zed, "zstd");
    }
    for n in [1, 2] {
        let mut chat = qwen::Chat::new(n, &m.project());
        for _ in 0..3 {
            chat.read(json!({"file_path": "h.rs"}), &output(5000));
        }
        chat.calls(1).save(home);
    }
    for n in [1, 2] {
        let mut chat = droid::Chat::new(n, &m.project());
        for _ in 0..3 {
            chat.read(json!({"file_path": "i.rs"}), &output(5000));
        }
        chat.say(droid::MODEL).save(home);
    }
    for n in [1, 2] {
        let mut chat = continue_dev::Chat::new(n, &m.project().display().to_string());
        for _ in 0..3 {
            chat.read(json!({"filepath": "j.rs"}), &output(5000));
        }
        chat.calls(1).save(home);
    }
    for n in [1, 2] {
        let mut chat = vibe::Chat::new(n, &m.project());
        for _ in 0..3 {
            chat.read(json!({"path": "k.rs"}), (0, 90), &output(5000));
        }
        chat.say().save(home);
    }
    // Cursor: a chat of the editor, one of its CLI and one of the renamed app.
    let cursor = cursor::database(home);
    let mut composer = Composer::new("a", &m.project());
    let mut chat = cursor::Chat::new("b", &m.project());
    for _ in 0..3 {
        composer.read(&m.project().join("l.rs"), &output(5000));
        chat.read(&m.project().join("l.rs"), &output(5000));
    }
    composer.say(0, 0).save(&cursor, true);
    chat.say().save_cli(home);
    chat.save_app(home);
    for (id, log) in [("a", true), ("b", false)] {
        let mut chat = copilot_vscode::Chat::new(id, &m.project());
        for _ in 0..3 {
            chat.read(&m.project().join("m.rs"), &output(5000));
        }
        chat.say().save(home, log);
    }
    for id in ["a", "b"] {
        let mut chat = copilot_cli::Chat::new(id, &m.project());
        for _ in 0..3 {
            chat.read(&m.project().join("n.rs"), &output(5000));
        }
        chat.say().save(home);
        let mut conversation = Conversation::new(id, &m.project());
        for _ in 0..3 {
            conversation.read(&m.project().join("o.rs"), &output(5000));
        }
        conversation.save(home, "antigravity-cli");
    }
    let mut chat = kiro::Chat::new(1, &m.project());
    let mut row = kiro::Row::new("b", &m.project());
    for _ in 0..3 {
        chat.tool("read", json!({"path": "p.rs"}), &output(5000), true);
        let text = json!({"Text": output(5000)});
        row.tool("fs_read", json!({"path": "p.rs"}), text, "Success");
    }
    chat.say().save(home);
    row.say().save(&kiro::database(home));
    for n in [1, 2] {
        let mut chat = grok::Chat::new(n, &m.project());
        for _ in 0..3 {
            chat.read(json!({"target_file": "q.rs"}), &output(5000));
        }
        chat.say().end(grok::MODEL).save(home);
    }
    let database = devin::database(home);
    for id in ["a", "b"] {
        let mut chat = devin::Chat::new(id, &m.project());
        for _ in 0..3 {
            chat.tool("read", json!({"file_path": "r.rs"}), &output(5000));
        }
        chat.say().save(&database);
    }
    let mut history = History::default();
    history.start(0).prompt("please").say("ok");
    history.save(&m.project());
    set_read_only(home, true);
    let before = snapshot(home);
    let report = m.only();
    let after = snapshot(home);
    set_read_only(home, false); // so the temp dir can be removed
                                // One re-read in each harness but Aider, which records none, and the dead path.
    let count = |rule| report.findings.iter().filter(|f| f.rule == rule).count();
    assert_eq!(count(RuleId::ReRead), report.harnesses.len() - 1);
    assert_eq!(count(RuleId::StaleLine), 1);
    assert_eq!(
        report.harnesses,
        [
            HarnessId::Cla,
            HarnessId::Cdx,
            HarnessId::Opc,
            HarnessId::Kil,
            HarnessId::Qwn,
            HarnessId::Gse,
            HarnessId::Fdr,
            HarnessId::Cln,
            HarnessId::Cnt,
            HarnessId::Cur,
            HarnessId::Cpv,
            HarnessId::Cpc,
            HarnessId::Grk,
            HarnessId::Vib,
            HarnessId::Kir,
            HarnessId::Agy,
            HarnessId::Zed,
            HarnessId::Dvn,
            HarnessId::Aid
        ]
    );
    assert!(before == after, "something under the home changed");
}
