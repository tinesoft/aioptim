//! `aioptim prices update`, against a local server: it asks first, and keeps only a good table.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use aioptim_core::{Env, Prices};
use tempfile::TempDir;

const API: &str =
    r#"{"anthropic": {"models": {"claude-next": {"cost": {"input": 3, "output": 15}}}}}"#;

/// Answers every request with `status` and `body`, and counts them.
fn serve(status: &'static str, body: &'static str) -> (String, Arc<AtomicU32>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/api.json", listener.local_addr().unwrap());
    let count = Arc::new(AtomicU32::new(0));
    let seen = count.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            seen.fetch_add(1, Ordering::SeqCst);
            let _ = stream.read(&mut [0; 4096]);
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (url, count)
}

fn env(dir: &TempDir, url: &str) -> Env {
    let home = dir.path().to_path_buf();
    Env::new(
        home.clone(),
        home.clone(),
        [
            ("AIOPTIM_HOME".to_owned(), home.display().to_string()),
            ("AIOPTIM_PRICES_URL".to_owned(), url.to_owned()),
        ],
    )
}

#[test]
fn a_yes_downloads_and_keeps_the_new_table() {
    let (url, _) = serve("200 OK", API);
    let dir = TempDir::new().unwrap();
    let env = env(&dir, &url);
    let mut shown = vec![];
    aioptim::update_prices(&env, &mut &b"y\n"[..], &mut shown, "2099-01-02").unwrap();
    let shown = String::from_utf8(shown).unwrap();
    assert!(
        shown.contains(&url) && shown.contains("Saved 1 model prices."),
        "{shown}"
    );
    let prices = Prices::read(&env);
    assert_eq!(prices.date, "2099-01-02");
    assert_eq!(prices.get("claude-next").unwrap().input, 3.0);
}

#[test]
fn anything_but_a_yes_downloads_nothing() {
    let (url, count) = serve("200 OK", API);
    let dir = TempDir::new().unwrap();
    let env = env(&dir, &url);
    for answer in ["\n", "n\n", ""] {
        aioptim::update_prices(&env, &mut answer.as_bytes(), &mut vec![], "2099-01-02").unwrap();
    }
    assert_eq!(count.load(Ordering::SeqCst), 0);
    assert_eq!(Prices::read(&env), Prices::bundled());
}

#[test]
fn a_failed_or_wrong_download_keeps_the_old_table() {
    for (status, body) in [("500 Oops", ""), ("200 OK", "<html>login</html>")] {
        let (url, _) = serve(status, body);
        let dir = TempDir::new().unwrap();
        let env = env(&dir, &url);
        let result = aioptim::update_prices(&env, &mut &b"y\n"[..], &mut vec![], "2099-01-02");
        assert!(result.is_err(), "{status}");
        assert_eq!(Prices::read(&env), Prices::bundled());
    }
}
