//! Redaction: secrets in message text are replaced by `<vendor prefix>…████████` (or
//! `xxx…████████` when there is no prefix) before anything is shown or exported.
//!
//! Pipeline, per text: one `aho-corasick` pass over the rules' keywords picks the candidate rules,
//! only those rules' regexes run, then each match goes through the rule's check (allowlist,
//! placeholder, entropy). Overlapping matches resolve by rule order: specific vendor rules come
//! first, the generic `*_KEY=` assignment rule last.
//!
//! Copied from aigrep (ADR 0001). Ruleset: see `.scratch/aioptim/research/redaction-ruleset.md`.
//!
//! The regexes are copied or adapted from gitleaks (`config/gitleaks.toml`) and ripsecrets
//! (`src/lib.rs`), both MIT-licensed. Nothing is taken from trufflehog (AGPL-3.0). Their notices:
//!
//! ```text
//! gitleaks — MIT License — Copyright (c) 2019 Zachary Rice
//! ripsecrets — MIT License — Copyright 2022 Brian Smith
//!
//! Permission is hereby granted, free of charge, to any person obtaining a copy of this software
//! and associated documentation files (the "Software"), to deal in the Software without
//! restriction, including without limitation the rights to use, copy, modify, merge, publish,
//! distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the
//! Software is furnished to do so, subject to the following conditions:
//!
//! The above copyright notice and this permission notice shall be included in all copies or
//! substantial portions of the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING
//! BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
//! NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
//! DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
//! OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
//! ```
//!
//! Vendor prefixes checked before shipping (2026-12-11):
//! - `sk-ant-oat01-` (Claude Code `setup-token`): Anthropic's docs don't state the prefix, so it has
//!   no rule of its own; the `sk-ant-<kind><nn>-` family rule covers it.
//! - `ya29.` (Google OAuth): Google documents access tokens as opaque with no stated format, so
//!   there is no `ya29.` rule. Such tokens are still caught as `Bearer` headers and as
//!   `access_token` assignments.

use std::borrow::Cow;
use std::sync::OnceLock;

use aho_corasick::AhoCorasick;
use regex::Regex;

/// The marker that replaces a secret, after its kept vendor prefix.
pub const MARK: &str = "…████████";

/// Stands in for the prefix when a secret has none.
const NO_PREFIX: &str = "xxx";

/// What a match must pass, beyond its regex, to be redacted.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Check {
    /// Every match is a secret.
    Always,
    /// Skips AWS's documented `…EXAMPLE` keys.
    NotExample,
    /// Skips placeholders and variable references.
    NotPlaceholder,
    /// The body after the prefix must look random: not all letters, not a placeholder, and at
    /// least this many bits of Shannon entropy per byte.
    Random(f64),
    /// The `*_KEY=` / `*_TOKEN=` / `*_SECRET=` assignment rule.
    Assignment,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Rule {
    id: &'static str,
    /// Group `s` is the secret (the whole match when absent); group `p`, at the start of `s`,
    /// is the vendor prefix kept in the output.
    re: &'static str,
    /// Lowercase literals; the regex only runs when one occurs (ASCII case ignored).
    keywords: &'static [&'static str],
    check: Check,
}

const fn rule(
    id: &'static str,
    re: &'static str,
    keywords: &'static [&'static str],
    check: Check,
) -> Rule {
    Rule {
        id,
        re,
        keywords,
        check,
    }
}

/// In priority order: on overlap, the earlier rule wins.
const RULES: &[Rule] = &[
    // E (first, so nothing inside a key block wins over it).
    rule(
        "private_key",
        r"(?i)-----BEGIN[ A-Z0-9_-]{0,100}PRIVATE KEY(?: BLOCK)?-----(?:\s|\\n)*(?P<s>[\s\S]{64,}?-----END[ A-Z0-9_-]{0,100}PRIVATE KEY(?: BLOCK)?-----|[\s\S]+)",
        &["-----begin"],
        Check::Always,
    ),
    // A. AI vendors
    rule(
        "anthropic",
        r"\b(?P<p>sk-ant-)[a-z]+\d{2}-[\w-]{20,}",
        &["sk-ant-"],
        Check::Always,
    ),
    rule(
        "openai",
        r"\b(?P<p>sk-)(?:(?:proj|svcacct|admin|service)-[\w-]{20,}|[A-Za-z0-9]{20}T3BlbkFJ[A-Za-z0-9]{20}\b)",
        &[
            "sk-proj-",
            "sk-svcacct-",
            "sk-admin-",
            "sk-service-",
            "t3blbkfj",
        ],
        Check::Always,
    ),
    rule(
        "openrouter",
        r"\b(?P<p>sk-)or-v1-[0-9a-f]{64}\b",
        &["sk-or-v1-"],
        Check::Always,
    ),
    rule(
        "xai",
        r"\b(?P<p>xai-)[0-9A-Za-z_]{80}\b",
        &["xai-"],
        Check::Always,
    ),
    rule(
        "groq",
        r"\b(?P<p>gsk_)[A-Za-z0-9]{52}\b",
        &["gsk_"],
        Check::Always,
    ),
    rule(
        "perplexity",
        r"\b(?P<p>pplx-)[A-Za-z0-9]{48}\b",
        &["pplx-"],
        Check::Always,
    ),
    rule(
        "huggingface",
        r"\b(?P<p>hf_|api_org_)[A-Za-z0-9]{34}\b",
        &["hf_", "api_org_"],
        Check::Always,
    ),
    rule(
        "google_api_key",
        r"\b(?P<p>AIza)[\w-]{35}\b",
        &["aiza"],
        Check::Always,
    ),
    // B. Code hosts and package registries
    rule(
        "github_token",
        r"\b(?P<p>gh[pousr]_)[A-Za-z0-9]{36}\b",
        &["ghp_", "gho_", "ghu_", "ghs_", "ghr_"],
        Check::Always,
    ),
    rule(
        "github_pat",
        r"\b(?P<p>github_pat_)\w{82}\b",
        &["github_pat_"],
        Check::Always,
    ),
    rule(
        "gitlab_pat",
        r"\b(?P<p>glpat-)[\w-]{20,}",
        &["glpat-"],
        Check::Always,
    ),
    rule(
        "npm_token",
        r"(?i)\b(?P<p>npm_)[a-z0-9]{36}\b",
        &["npm_"],
        Check::Always,
    ),
    rule(
        "pypi_token",
        r"(?P<p>pypi-)AgEIcHlwaS5vcmc[\w-]{50,}",
        &["pypi-ageichlwas5vcmc"],
        Check::Always,
    ),
    rule(
        "npmrc_auth",
        r"//[^\s]+/:_authToken=(?P<s>[\w-]{8,})",
        &["_authtoken"],
        Check::Always,
    ),
    // C. Cloud
    rule(
        "aws_access_key_id",
        r"\b(?P<p>A3T[A-Z0-9]|AKIA|ASIA|ABIA|ACCA)[A-Z2-7]{16}\b",
        &["akia", "asia", "abia", "acca", "a3t"],
        Check::NotExample,
    ),
    rule(
        "aws_secret_key",
        r"(?i)aws_?secret_?access_?key\W{0,5}(?P<s>[A-Za-z0-9/+]{40})\b",
        &["aws_secret", "awssecret"],
        Check::NotExample,
    ),
    rule(
        "azure_storage_key",
        r"AccountKey=(?P<s>[A-Za-z0-9+/=]{88})",
        &["accountkey="],
        Check::Always,
    ),
    rule(
        "digitalocean",
        r"\b(?P<p>do[por]_v1_)[a-f0-9]{64}\b",
        &["dop_v1_", "doo_v1_", "dor_v1_"],
        Check::Always,
    ),
    // D. SaaS
    rule(
        "slack_token",
        r"\b(?P<p>xox[abposre]-)[0-9A-Za-z-]{10,}",
        &["xox"],
        Check::Always,
    ),
    rule(
        "slack_app_token",
        r"(?i)\b(?P<p>xapp-)\d-[A-Z0-9]+-\d+-[a-z0-9]+",
        &["xapp-"],
        Check::Always,
    ),
    rule(
        "slack_webhook",
        r"(?P<p>hooks\.slack\.com/)(?:services|workflows|triggers)/[A-Za-z0-9+/]{43,56}",
        &["hooks.slack.com"],
        Check::Always,
    ),
    rule(
        "stripe",
        r"\b(?P<p>[rs]k_(?:test|live|prod)_)[A-Za-z0-9]{10,99}\b",
        &[
            "sk_test_", "sk_live_", "sk_prod_", "rk_test_", "rk_live_", "rk_prod_",
        ],
        Check::Always,
    ),
    rule(
        "sendgrid",
        r"\b(?P<p>SG\.)[\w-]{22}\.[\w-]{43}\b",
        &["sg."],
        Check::Always,
    ),
    // `SK` + 32 hex collides with digests, so the rule only runs when the text names Twilio.
    rule(
        "twilio",
        r"\b(?P<p>SK)[0-9a-fA-F]{32}\b",
        &["twilio"],
        Check::Random(3.0),
    ),
    // E. Structural and generic
    rule(
        "age_key",
        r"(?P<p>AGE-SECRET-KEY-1)[0-9A-Z]{58}",
        &["age-secret-key-1"],
        Check::Always,
    ),
    rule(
        "jwt",
        r"\b(?P<p>eyJ)[\w-]{10,}\.eyJ[\w-]{10,}\.[\w-]{10,}",
        &["eyj"],
        Check::Always,
    ),
    // After the specific `sk-` rules: DeepSeek, Moonshot and other OpenAI-compatible vendors.
    rule(
        "sk_generic",
        r"\b(?P<p>sk-)[A-Za-z0-9_-]{32,}",
        &["sk-"],
        Check::Random(3.5),
    ),
    rule(
        "url_credentials",
        r"\b[a-z][a-z0-9+.-]{1,20}://[^\s:/@]{1,64}:(?P<s>[^\s:/@]{3,128})@",
        &["://"],
        Check::NotPlaceholder,
    ),
    rule(
        "auth_header",
        r"(?i)\b(?:authorization\s*[:=]\s*(?:bearer|basic|token)|bearer)\s+(?P<s>[\w.~+/=-]{16,})",
        &["bearer", "authorization"],
        Check::NotPlaceholder,
    ),
    rule(
        "generic_assignment",
        r#"(?i)\b(?P<k>[A-Z0-9_.-]{0,40}(?:key|secret|token|passw(?:or)?d|pwd|credentials?|auth)[A-Z0-9_.-]{0,20})["']?\s*(?:=>|:=|=|:)\s*["'`]?(?P<s>[^\s"'`;,]{10,200})"#,
        &[
            "key",
            "secret",
            "token",
            "passw",
            "pwd",
            "credential",
            "auth",
        ],
        Check::Assignment,
    ),
];

struct Compiled {
    keywords: AhoCorasick,
    /// Keyword pattern index → rule index.
    keyword_rule: Vec<usize>,
    regexes: Vec<Regex>,
    dotenv: Regex,
}

fn compiled() -> &'static Compiled {
    static COMPILED: OnceLock<Compiled> = OnceLock::new();
    COMPILED.get_or_init(|| {
        let mut words = Vec::new();
        let mut keyword_rule = Vec::new();
        for (i, rule) in RULES.iter().enumerate() {
            for word in rule.keywords {
                words.push(*word);
                keyword_rule.push(i);
            }
        }
        Compiled {
            keywords: AhoCorasick::builder()
                .ascii_case_insensitive(true)
                .build(&words)
                .expect("keywords build"),
            keyword_rule,
            regexes: RULES
                .iter()
                .map(|r| Regex::new(r.re).unwrap_or_else(|e| panic!("rule {}: {e}", r.id)))
                .collect(),
            dotenv: Regex::new(r"^\s*(?:export\s+)?$").expect("dotenv regex"),
        }
    })
}

/// One secret to replace: `text[start..end]`, keeping `text[start..start + keep]`.
struct Span {
    rule: usize,
    start: usize,
    end: usize,
    keep: usize,
}

/// The byte ranges of every secret [`redact`] would replace in `text`, sorted: what the reader
/// styles once the user reveals a session.
pub fn secrets(text: &str) -> Vec<std::ops::Range<usize>> {
    spans(text).into_iter().map(|s| s.start..s.end).collect()
}

/// The secrets in `text`, sorted, none overlapping.
fn spans(text: &str) -> Vec<Span> {
    let c = compiled();
    let mut candidates = vec![false; RULES.len()];
    for m in c.keywords.find_overlapping_iter(text) {
        candidates[c.keyword_rule[m.pattern().as_usize()]] = true;
    }
    let mut spans = Vec::new();
    for (i, rule) in RULES.iter().enumerate().filter(|(i, _)| candidates[*i]) {
        for caps in c.regexes[i].captures_iter(text) {
            let secret = caps
                .name("s")
                .unwrap_or_else(|| caps.get(0).expect("group 0"));
            let keep = caps.name("p").map_or(0, |p| p.end() - secret.start());
            if secret.as_str().contains('█') || !passes(rule, &caps, secret.as_str(), keep, text, c)
            {
                continue;
            }
            spans.push(Span {
                rule: i,
                start: secret.start(),
                end: secret.end(),
                keep,
            });
        }
    }
    // Earlier rules win; then drop every span that overlaps one already taken.
    spans.sort_by_key(|s| (s.rule, s.start));
    let mut taken: Vec<Span> = Vec::new();
    for span in spans {
        if taken
            .iter()
            .all(|t| span.end <= t.start || t.end <= span.start)
        {
            taken.push(span);
        }
    }
    taken.sort_by_key(|s| s.start);
    taken
}

/// Replaces every secret in `text` with `<prefix>…████████`. Idempotent; borrows when nothing
/// matched.
pub fn redact(text: &str) -> Cow<'_, str> {
    let taken = spans(text);
    if taken.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for s in taken {
        out.push_str(&text[at..s.start]);
        out.push_str(if s.keep == 0 {
            NO_PREFIX
        } else {
            &text[s.start..s.start + s.keep]
        });
        out.push_str(MARK);
        at = s.end;
    }
    out.push_str(&text[at..]);
    Cow::Owned(out)
}

fn passes(
    rule: &Rule,
    caps: &regex::Captures,
    secret: &str,
    keep: usize,
    text: &str,
    c: &Compiled,
) -> bool {
    match rule.check {
        Check::Always => true,
        Check::NotExample => !secret.contains("EXAMPLE"),
        Check::NotPlaceholder => !is_placeholder(secret),
        Check::Random(min) => looks_random(&secret[keep..], min),
        Check::Assignment => {
            let key = caps.name("k").expect("assignment key");
            if is_allowed_key(&key.as_str().to_ascii_lowercase()) {
                return false;
            }
            let line_start = text[..key.start()].rfind('\n').map_or(0, |i| i + 1);
            let dotenv = key.as_str() == key.as_str().to_ascii_uppercase()
                && text[key.end()..].starts_with('=')
                && c.dotenv.is_match(&text[line_start..key.start()]);
            looks_random(secret, if dotenv { 3.0 } else { 3.5 })
        }
    }
}

fn looks_random(value: &str, min_entropy: f64) -> bool {
    let all_alpha = value
        .bytes()
        .all(|b| b.is_ascii_alphabetic() || matches!(b, b'_' | b'.' | b'-'));
    !all_alpha && !is_placeholder(value) && entropy(value) >= min_entropy
}

/// Shannon entropy, in bits per byte.
fn entropy(value: &str) -> f64 {
    let mut counts = [0usize; 256];
    for b in value.bytes() {
        counts[b as usize] += 1;
    }
    let len = value.len() as f64;
    counts
        .iter()
        .filter(|&&n| n > 0)
        .map(|&n| {
            let p = n as f64 / len;
            -p * p.log2()
        })
        .sum()
}

fn is_placeholder(value: &str) -> bool {
    const STARTS: &[&str] = &[
        "$",
        "%",
        "<",
        "{{",
        "process.env",
        "os.environ",
        "env::",
        "os.getenv",
    ];
    const CONTAINS: &[&str] = &[
        "xxx",
        "***",
        "…",
        "your_",
        "your-",
        "changeme",
        "example",
        "placeholder",
        "dummy",
        "redacted",
    ];
    const EQUALS: &[&str] = &[
        "true",
        "false",
        "null",
        "none",
        "undefined",
        "password",
        "passwd",
        "secret",
        "token",
    ];
    let v = value.to_lowercase();
    STARTS.iter().any(|s| v.starts_with(s))
        || CONTAINS.iter().any(|s| v.contains(s))
        || EQUALS.contains(&v.as_str())
        || v.find('<').is_some_and(|i| v[i..].contains('>'))
}

/// Key names that hold something other than a secret (`max_tokens`, `csrf_token`, `key_id`, …).
fn is_allowed_key(key: &str) -> bool {
    const ENDS: &[&str] = &[
        "_id",
        "_name",
        "_url",
        "_uri",
        "_endpoint",
        "_path",
        "_file",
        "_dir",
        "_type",
        "_count",
        "_length",
        "_len",
        "_size",
        "_limit",
        "tokens",
        "_ttl",
        "_header",
        "_field",
        "_env",
        "_var",
        "_prefix",
    ];
    const CONTAINS: &[&str] = &[
        "public",
        "publishable",
        "csrf",
        "xsrf",
        "keyboard",
        "monkey",
        "hotkey",
        "keymap",
        "keypress",
        "keydown",
        "keyup",
    ];
    ENDS.iter().any(|s| key.ends_with(s)) || CONTAINS.iter().any(|s| key.contains(s))
}
