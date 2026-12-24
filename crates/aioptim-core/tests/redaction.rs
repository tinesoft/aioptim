//! Redaction, copied from aigrep: secrets go, ordinary text stays.

use aioptim_core::redact::redact;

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
