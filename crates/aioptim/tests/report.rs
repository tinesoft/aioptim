//! `aioptim report`: what it writes, and what it keeps out.

mod common;

use std::fs;
use std::path::PathBuf;

use common::{write, Machine, Transcript};
use serde_json::Value;

const SECRET: &str = "sk-ant-api03-hJ7qX2vL9mRt4WbZhJ7qX2vL9mRt4WbZ";
const ATTACK: &str = "<script>alert(1)</script> [x](javascript:1) @someone";

/// Sessions with a hostile title, a hostile error, and a correction said twice.
fn machine() -> Machine {
    let m = Machine::with_findings();
    for id in ["h1", "h2"] {
        let mut t = Transcript::new(id, &m.project(), 1);
        t.prompt(&format!("{ATTACK} {SECRET}"));
        for _ in 0..3 {
            t.fail("make all", 9, &format!("{ATTACK} {SECRET} broke"));
        }
        for _ in 0..3 {
            t.read("src/<b>.rs", 5000);
        }
        t.calls(2).save(m.home.path());
    }
    m
}

fn written(m: &Machine, args: &[&str]) -> (PathBuf, String) {
    let mut all = vec!["report"];
    all.extend(args);
    let out = m.ok(&all);
    let path = out.trim().strip_prefix("Wrote ").unwrap().to_owned();
    let path = m.home.path().join(path.strip_prefix("~/").unwrap());
    let text = fs::read_to_string(&path).unwrap();
    (path, text)
}

#[test]
fn html_is_one_page_that_loads_and_runs_nothing() {
    let m = machine();
    let (path, page) = written(&m, &["."]);
    assert_eq!(path, m.project().join("aioptim-shop.html"));
    assert!(page.starts_with("<!doctype html>"));
    assert!(page.contains("<h1>What to change in shop</h1>"));
    assert!(page.contains("Stop re-reading src/app.rs"));
    assert!(page.contains("default-src 'none'"));
    let (_, full) = written(&m, &[".", "--evidence"]);
    for page in [&page, &full] {
        for bad in [
            "<script", "<b>", "http://", "https://", "src=", "href=", "url(", "@import",
        ] {
            assert!(!page.contains(bad), "{bad}");
        }
        assert!(page.contains("src/&lt;b&gt;.rs"), "{page}");
    }
    assert!(full.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
}

#[test]
fn excerpts_are_there_only_on_request_and_secrets_never() {
    let m = machine();
    for format in ["html", "md", "json"] {
        let (_, text) = written(&m, &[".", "--format", format]);
        assert!(text.contains("fail"), "{text}");
        for private in ["alert(1)", "someone", "broke", "hJ7qX2vL9mRt4WbZ"] {
            assert!(!text.contains(private), "{private} in {format}: {text}");
        }
        assert!(
            !text.contains(&*m.home.path().to_string_lossy()),
            "{format}"
        );
        let (_, text) = written(&m, &[".", "--format", format, "--evidence"]);
        assert!(
            text.contains("alert(1)") && text.contains("broke"),
            "{format}: {text}"
        );
        assert!(!text.contains("hJ7qX2vL9mRt4WbZ"), "{format}");
    }
}

#[test]
fn a_private_key_or_a_split_token_is_in_no_output() {
    let m = machine();
    let body = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASC\n".repeat(4);
    let key = format!("-----BEGIN PRIVATE KEY-----\n{body}-----END PRIVATE KEY-----\n");
    write(&m.project().join("CLAUDE.md"), &key);
    write(&m.project().join(".claude/CLAUDE.md"), &key);
    for id in ["c1", "c2"] {
        let mut t = Transcript::new(id, &m.project(), 1);
        // What a terminal doesn't show must not hide the token either.
        let split = SECRET.replace("mRt4", "m\0Rt4");
        for _ in 0..3 {
            t.fail("make api", 9, &format!("error: {split}"));
        }
        t.save(m.home.path());
    }
    let mut all = vec![
        m.ok(&["findings"]),
        m.ok(&["findings", "--json"]),
        m.ok(&["report", ".", "--evidence"]),
    ];
    for format in ["html", "md", "json"] {
        all.push(written(&m, &[".", "--evidence", "--format", format]).1);
    }
    assert!(all[0].contains("Keep one copy"), "{}", all[0]);
    for text in all {
        for part in ["MIIEvQ", "hJ7qX2vL9m"] {
            assert!(!text.contains(part), "{part}: {text}");
        }
    }
}

#[test]
fn a_repeated_correction_is_reported_without_its_words() {
    let m = Machine::new();
    for id in ["c1", "c2", "c3"] {
        let mut t = Transcript::new(id, &m.project(), 1);
        t.calls(1)
            .prompt("No, don't mock the payment database in tests")
            .calls(1);
        t.save(m.home.path());
    }
    let all = m.ok(&["findings"]);
    assert!(all.contains("payment database"), "{all}");
    for format in ["html", "md", "json"] {
        let (_, text) = written(&m, &[".", "--format", format]);
        assert!(
            text.contains("Write down a correction you repeat"),
            "{text}"
        );
        assert!(!text.contains("payment"), "{format}: {text}");
    }
}

#[test]
fn markdown_shows_text_as_text() {
    let m = machine();
    let (path, text) = written(&m, &[".", "--format", "md", "--evidence"]);
    assert_eq!(path.extension().unwrap(), "md");
    assert!(text.starts_with("# What to change in shop\n"));
    assert!(
        text.contains("\\<script\\>alert(1)\\</script\\> \\[x\\](javascript:1) @<!-- -->someone"),
        "{text}"
    );
    assert!(text.contains("`src/<b>.rs`"), "{text}");
    assert!(text.contains("```diff\n"));
}

#[test]
fn json_holds_the_open_findings() {
    let m = machine();
    let (_, text) = written(&m, &[".", "--format", "json"]);
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["project"], "~/code/shop");
    assert_eq!(v["sessions"], 4);
    let rules: Vec<_> = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| &f["rule"])
        .collect();
    assert!(rules.contains(&&Value::from("re-read")), "{rules:?}");
    assert!(rules.contains(&&Value::from("retry-loop")), "{rules:?}");
}

#[test]
fn a_file_that_is_there_is_never_replaced() {
    let m = machine();
    let first = m.project().join("aioptim-shop.html");
    write(&first, "mine");
    let (path, _) = written(&m, &["."]);
    assert_eq!(path, m.project().join("aioptim-shop-2.html"));
    assert_eq!(fs::read_to_string(first).unwrap(), "mine");
}

#[test]
fn it_is_about_one_project_or_the_global_setup() {
    let m = machine();
    let (path, text) = written(&m, &["--global", "--format", "md"]);
    assert_eq!(path, m.project().join("aioptim-global-setup.md"));
    assert!(text.starts_with("# What to change in the global setup\n"));
    for args in [
        &["report"][..],
        &["report", ".", "--global"],
        &["report", ".", "--format", "pdf"],
    ] {
        assert_eq!(m.run(args).status.code(), Some(2), "{args:?}");
    }
    assert_eq!(m.run(&["report", "/nowhere"]).status.code(), Some(1));
}
