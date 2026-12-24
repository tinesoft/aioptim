//! Redaction, copied from aigrep: secrets go, ordinary text stays.

use aioptim_core::redact::{redact, redact_lines};

#[test]
fn secrets_are_replaced_and_keep_their_prefix() {
    for (text, want) in [
        (
            "key sk-ant-api03-hJ7qX2vL9mRt4WbZhJ7qX2vL9mRt4WbZ end",
            "key sk-ant-…████████ end",
        ),
        ("ghp_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8", "ghp_…████████"),
    ] {
        assert_eq!(redact(text), want);
    }
    let key = "-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEA\n-----END RSA PRIVATE KEY-----";
    assert!(!redact(key).contains("MIIEpAIBAAKCAQEA"));
    let assigned = redact("export DB_PASSWORD=x7Qp2LmZ9vRt4KwB").into_owned();
    assert!(!assigned.contains("x7Qp2LmZ9vRt4KwB"), "{assigned}");
}

#[test]
fn ordinary_text_is_unchanged() {
    for text in [
        "error: connection refused on :5432",
        "API_KEY=$MY_KEY cargo test",
        "fix the token count in src/tokens.rs",
    ] {
        assert_eq!(redact(text), text);
    }
}

/// Made up, and in no vendor's list: 36 characters, as after `ghp_`.
const BODY: &str = "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8";

fn gone(text: &str, secret: &str) {
    let safe = redact(text);
    assert!(!safe.contains(secret), "{text}\n→ {safe}");
    assert_eq!(redact(&safe), safe, "redacting twice changes nothing");
}

#[test]
fn a_token_is_found_after_an_escaped_line_end_or_a_colour() {
    // JSON inside a result, and a coloured terminal: a letter stands right before the token.
    for before in ["\\n", "\\t", "\u{1b}[32m", "\\u001b[1;32m", "token%3D"] {
        gone(&format!("{before}ghp_{BODY}"), BODY);
    }
}

#[test]
fn a_private_key_is_found_whatever_stands_near_it() {
    let body = format!("{BODY}{BODY}\n{BODY}");
    let key = format!("-----BEGIN PRIVATE KEY-----\n{body}\n-----END PRIVATE KEY-----");
    // A progress bar has the sign that marks a redaction.
    gone(
        &format!("-----BEGIN PRIVATE KEY-----\n{body}\n████ 100%"),
        BODY,
    );
    // One key is redacted already, and another one follows.
    gone(&format!("{}\n{key}", redact(&key)), BODY);
}

#[test]
fn a_secret_is_replaced_to_its_end() {
    let long = BODY.repeat(8);
    for text in [
        format!("API_KEY={long}"),
        format!("ghs_{long}"),
        format!("sk_live_{long}"),
        // A vendor's rule knows the start of it, and the header's rule all of it.
        format!("Authorization: Bearer glpat-abcdefghij0123456789.01.{BODY}"),
        format!("{}_PASSWORD={BODY}", "LONG_NAME".repeat(6)),
    ] {
        gone(&text, &BODY[8..]);
    }
}

#[test]
fn a_secret_is_found_in_escaped_json_and_after_another_value() {
    for text in [
        format!(r#"{{\"api_key\": \"{BODY}\"}}"#),
        format!(r#"{{"Authorization": "Basic {BODY}"}}"#),
        format!(r#"-H "{{\"Authorization\": \"Basic {BODY}\"}}""#),
        // The first name isn't a secret's, and its value holds the second one.
        format!("https://x.dev/?max_tokens=4096000000&access_token={BODY}"),
        format!("KEY=$NAME_OF_IT&secret={BODY}"),
    ] {
        gone(&text, BODY);
    }
}

#[test]
fn a_password_is_found_in_an_address_and_in_an_option() {
    for text in [
        "redis://:x7Qp2LmZ9vRt@cache:6379",
        "postgres://app:%21x7Qp2LmZ9vRt@db/shop",
        "postgres://app:a@x7Qp2LmZ9vRt@db/shop",
        "postgres://app:a:x7Qp2LmZ9vRt@db/shop",
        "curl -s -u admin:x7Qp2LmZ9vRt https://x.dev",
        "curl --user 'admin:x7Qp2LmZ9vRt' https://x.dev",
        "deploy --token x7Qp2LmZ9vRt4KwB",
        "psql --password 'x7Qp2LmZ9vRt4KwB'",
    ] {
        gone(text, "x7Qp2LmZ9vRt");
    }
}

#[test]
fn text_that_looks_like_a_secret_stays() {
    for text in [
        "http://localhost:8080/a@b",
        "git clone https://github.com/tinesoft/aioptim.git",
        "docker run -u 1000:1000 node",
        "curl -u $USER:$TOKEN https://x.dev",
        "psql --password %DB_PASSWORD%",
        "gh auth login --with-token < token.txt",
        "deploy --token-file secrets/deploy.txt",
        "max_tokens=4096000000&top=1",
        "the disk-usage-of-the-build-folder-2024-is-over-the-limit",
        "████ 100% of the tokens",
    ] {
        assert_eq!(redact(text), text);
    }
}

#[test]
fn lines_of_a_private_key_are_each_replaced() {
    let text = format!(
        "a\n-----BEGIN PRIVATE KEY-----\n{BODY}\n{BODY}\nxy==\n-----END PRIVATE KEY----- ghp_{BODY}\nb\n"
    );
    let lines = redact_lines(&text);
    assert_eq!(lines.len(), text.lines().count());
    assert_eq!((lines[0].as_str(), lines[6].as_str()), ("a", "b"));
    let all = lines.join("\n");
    assert!(!all.contains(BODY) && !all.contains("xy=="), "{all}");
}
