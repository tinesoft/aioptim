# Research: secret redaction ruleset

Answers [issue 06](../issues/06-redaction-ruleset.md). Context: the "Secrets" bullet in
[`docs/design/plan.md`](../../../docs/design/plan.md) and **Redaction** in
[`GLOSSARY.md`](../../../GLOSSARY.md).

Researched 2026-12-10. Regexes below are in Rust `regex` syntax. Unless noted otherwise they are
taken from the default gitleaks config, which is MIT-licensed.

## TL;DR

- Ship about **30 rules** in 5 groups: AI vendors (9), code hosts and package registries (6),
  cloud (5), SaaS (6), and structural/generic (6). The last group includes **one entropy-gated
  `*_KEY=` / `*_TOKEN=` / `*_SECRET=` assignment rule**. The full table is below.
- **Entropy rule.** This is the gitleaks `generic-api-key` approach, simplified:
  - Value length is 10–200.
  - Shannon entropy is **≥ 3.5 bits/char** (the gitleaks threshold), or **≥ 3.0** when the key
    is UPPER_SNAKE env-style, which is a stronger signal.
  - The value is not purely `[A-Za-z_.-]`.
  - The value is not a placeholder or variable reference.
- **Performance.**
  - Run one **Aho-Corasick keyword prefilter** pass per message (case-insensitive, about 40
    literals).
  - Run only the candidate rules' `Regex::captures_iter`.
  - Run the entropy check last.
  - A plain `RegexSet` can't return match positions, so it would need a second scan anyway
    (see the regex docs). The keyword prefilter is the same design gitleaks uses through its
    `keywords` field.
  - Most messages contain no keyword, so the cost is roughly one memchr-speed pass.
- **Redact at index time, not only at render time.** Store redacted text in SQLite/FTS5 so the
  cache DB never becomes a second copy of the user's secrets. **Reveal** re-reads the original from
  the harness file, which is read-only access and is allowed.
- **Crates:**
  - Use `regex` and `aho-corasick` (both MIT OR Apache-2.0).
  - Hand-roll Shannon entropy in about 10 lines.
  - Copy regexes from **gitleaks (MIT)** and **ripsecrets (MIT)**, with attribution.
  - **Do not copy code from trufflehog (AGPL-3.0).** Use it only to confirm token formats.
- **Top false-positive risks:**
  1. The generic assignment rule on hashes, UUIDs and base64 blobs in code.
  2. JWT-looking strings in docs.
  3. Twilio `SK[0-9a-f]{32}` on hex digests.
  4. The `sk-` catch-all.
  5. AWS's documented example key `AKIAIOSFODNN7EXAMPLE`.

  In aigrep a false positive only hides text, but it also makes that text unsearchable, so
  allowlists still matter.

## Primary sources consulted

| # | Source | What it gave |
|---|---|---|
| S1 | gitleaks default config, `config/gitleaks.toml` on `master` (https://github.com/gitleaks/gitleaks/blob/master/config/gitleaks.toml). It is auto-generated from `cmd/generate/config`, has 222 rules and needs `minVersion = v8.25.0` | Rule regexes, `entropy` thresholds, `keywords`, generic-key allowlist and stopwords |
| S2 | gitleaks `LICENSE` | MIT, © 2019 Zachary Rice |
| S3 | trufflehog detectors `pkg/detectors/{xai,anthropic,openai,groq,huggingface,deepseek,openrouter,gemini}/*.go` on `main` | Independent confirmation of formats; xAI, Groq and OpenRouter formats that gitleaks lacks |
| S4 | trufflehog `LICENSE` | **AGPL-3.0**: do not copy code |
| S5 | GitHub Docs, "About authentication to GitHub" (https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/about-authentication-to-github) | Prefixes `ghp_`, `github_pat_`, `gho_`, `ghu_`, `ghs_`, `ghr_` |
| S6 | GitHub Blog, "Behind GitHub's new authentication token formats" (2021, updated 2023) (https://github.blog/engineering/platform-security/behind-githubs-new-authentication-token-formats/) | 3-letter `gh?_` prefix; `_` is chosen because it is not a base64 character; last 6 chars are a CRC32 checksum in base62; "prefix alone … false positive rate … down to 0.5%"; checksum "virtually eliminates false positives" |
| S7 | GitHub Docs, "Supported secret scanning patterns" (https://docs.github.com/en/code-security/secret-scanning/introduction/supported-secret-scanning-patterns) | The token types that vendors register: Anthropic (`anthropic_api_key`, `_admin_`, `_user_`, `_service_`, `anthropic_session_id`), OpenAI, xAI, Groq, Perplexity, DeepSeek, Mistral, OpenRouter, HF, Google (`google_api_key`, `google_gemini_api_key`, `google_oauth_access_token`, …), Slack (incl. webhook/workflow URLs), Stripe, AWS |
| S8 | AWS IAM User Guide, "IAM identifiers", unique-ID prefixes (https://docs.aws.amazon.com/IAM/latest/UserGuide/reference_identifiers.html) | `AKIA` = access key, `ASIA` = temporary (STS) access key, plus `ABIA`, `ACCA`; non-secret IDs `AIDA`/`AROA`/`AGPA`/`APKA`. Example ID in the docs: `AIDAJQABLZS4A3QDU576Q` |
| S9 | Stripe Docs, "API keys" (https://docs.stripe.com/keys) | `sk_test_`/`sk_live_` (secret), `rk_live_` (restricted), `pk_*` (publishable, **not secret**) |
| S10 | Slack API, "Token types" (https://api.slack.com/concepts/token-types) | `xoxb-` (bot), `xoxp-` (user), `xapp-` (app-level) |
| S11 | ripsecrets, `src/lib.rs` and `src/matcher/p_random.rs` on `main`, MIT (https://github.com/sirwart/ripsecrets) | A compact Rust prefix list (about 28 patterns), the "random string in secret-like variable" approach, and a probability-of-randomness scorer that is an alternative to Shannon entropy. Its README benchmark: 0.32 s vs trufflehog 31 s on the Sentry repo, using one combined regex |
| S12 | Nosey Parker (https://github.com/praetorian-inc/noseyparker), Apache-2.0 | 188 rules, Vectorscan-based. **Archived 2026-04-24, replaced by "Titus"** (licence not checked) |
| S13 | `regex` crate docs, `RegexSet` (https://docs.rs/regex/latest/regex/struct.RegexSet.html) | A set reports *which* patterns matched, never where. To get spans you compile each pattern as its own `Regex` and re-scan the haystack |

Regex flavour: gitleaks is written in Go (RE2 syntax), which is almost a subset of Rust `regex`.
Inline flag groups such as `(?-i:…)` and `(?i:…)`, `\x60`, and `\b` all port directly. Neither
engine has lookaround or backreferences, so nothing needs rewriting.

## Recommended ruleset (30 rules)

`id` is what aigrep would emit, for example in `--json` as a redaction kind. **Keep** is how many
leading characters to show before `…████████`. The plan's reveal modal shows `VAR=sk-…████████`,
so keep the vendor prefix, which is not secret. Use `xxx` when there is no prefix.

FP means the false-positive risk in AI-session text, which is mostly code, logs, docs and diffs:

- **L**: a vendor-unique prefix, with a fixed length and/or checksum.
- **M**: a short or common prefix, or a hex/base64 body that can collide.
- **H**: context-only (keyword + randomness).

### A. AI vendors

| id | regex | keywords | FP | source |
|---|---|---|---|---|
| `anthropic` | `\bsk-ant-[a-z]+\d{2}-[\w-]{20,}` | `sk-ant-` | L | Generalises S1/S3. gitleaks pins `sk-ant-(api03\|admin01)-[\w-]{93}AA`. The general form also covers the other Anthropic token kinds listed in S7 (user/service keys, session IDs) and Claude Code's OAuth tokens (`sk-ant-oat01-…`, **observed in Claude Code, not in S1/S3: verify**) |
| `openai` | `\bsk-(?:proj\|svcacct\|admin\|service)-[\w-]{20,}` and `\bsk-[A-Za-z0-9]{20}T3BlbkFJ[A-Za-z0-9]{20}\b` | `sk-proj-`, `sk-svcacct-`, `sk-admin-`, `t3blbkfj` | L | S1 (gitleaks needs the `T3BlbkFJ` marker, which is base64 of "OpenAI"), S3. The prefix-only form is deliberately looser so it survives format changes |
| `openrouter` | `\bsk-or-v1-[0-9a-f]{64}\b` | `sk-or-v1-` | L | S3 |
| `sk_generic` | `\bsk-[A-Za-z0-9_-]{32,}` + entropy ≥ 3.5 | `sk-` | M | Catch-all for DeepSeek (`sk-[a-z0-9]{32}`, S3, which trufflehog itself only accepts near the word "deepseek"), Moonshot and other OpenAI-compatible vendors. Order it after the specific `sk-` rules |
| `xai` | `\bxai-[0-9A-Za-z_]{80}\b` | `xai-` | L | S3 (gitleaks has no xAI rule); S7 lists `xai_api_key` |
| `groq` | `\bgsk_[A-Za-z0-9]{52}\b` | `gsk_` | L | S3; S7 |
| `perplexity` | `\bpplx-[A-Za-z0-9]{48}\b` | `pplx-` | L | S1 |
| `huggingface` | `\b(?:hf_\|api_org_)[A-Za-z0-9]{34}\b` | `hf_`, `api_org_` | L/M (`hf_` is short, but the fixed 34-char body helps) | S1, S3 |
| `google_api_key` | `\bAIza[\w-]{35}\b` | `aiza` | L | S1 (`entropy = 4`), S11. Covers Gemini keys too (S7 `google_gemini_api_key`, same `AIza` format) |

### B. Code hosts and package registries

| id | regex | keywords | FP | source |
|---|---|---|---|---|
| `github_token` | `\bgh[pousr]_[A-Za-z0-9]{36}\b` | `ghp_`, `gho_`, `ghu_`, `ghs_`, `ghr_` | L | S1, S5, S6 (CRC32 checksum; could be validated to make FP ≈ 0, though it isn't needed) |
| `github_pat` | `\bgithub_pat_\w{82}\b` | `github_pat_` | L | S1, S5 |
| `gitlab_pat` | `\bglpat-[\w-]{20,}` | `glpat-` | L | S1 (`{20}`); the open upper bound allows for newer, longer formats |
| `npm_token` | `(?i)\bnpm_[a-z0-9]{36}\b` | `npm_` | L/M | S1, S11 |
| `pypi_token` | `pypi-AgEIcHlwaS5vcmc[\w-]{50,}` | `pypi-ageichlwas5vcmc` | L | S1 |
| `npmrc_auth` | `//[^\s]+/:_authToken=([\w-]{8,})` | `_authtoken` | L | S11 |

### C. Cloud

| id | regex | keywords | FP | source |
|---|---|---|---|---|
| `aws_access_key_id` | `\b(?:A3T[A-Z0-9]\|AKIA\|ASIA\|ABIA\|ACCA)[A-Z2-7]{16}\b` | `akia`, `asia`, `abia`, `acca`, `a3t` | L | S1, S8. **Allowlist `…EXAMPLE` suffixes**: AWS docs use `AKIAIOSFODNN7EXAMPLE` everywhere and gitleaks allowlists it. Don't match `AIDA`/`AROA`, which are not secrets (S8) |
| `aws_secret_key` | `(?i)aws_?secret_?access_?key\W{0,5}([A-Za-z0-9/+]{40})\b` | `aws_secret`, `awssecret` | L | Context rule. gitleaks has no standalone rule and leaves this to `generic-api-key`. S7 lists `aws_secret_access_key` |
| `azure_storage_key` | `AccountKey=([A-Za-z0-9+/=]{88})` | `accountkey=` | L | S11 |
| `digitalocean` | `\bdo[por]_v1_[a-f0-9]{64}\b` | `dop_v1_`, `doo_v1_`, `dor_v1_` | L | S1 |
| `google_oauth` | `\bya29\.[\w-]{20,}` | `ya29.` | L | Matches S7's `google_oauth_access_token`. **The prefix comes from memory, not S1: verify** |

### D. SaaS

| id | regex | keywords | FP | source |
|---|---|---|---|---|
| `slack_token` | `\bxox[abposre]-[0-9A-Za-z-]{10,}` | `xox` | L | S1 (several rules merged), S10, S11 |
| `slack_app_token` | `(?i)\bxapp-\d-[A-Z0-9]+-\d+-[a-z0-9]+` | `xapp-` | L | S1, S10 |
| `slack_webhook` | `hooks\.slack\.com/(?:services\|workflows\|triggers)/[A-Za-z0-9+/]{43,56}` | `hooks.slack.com` | L | S1, S7 |
| `stripe` | `\b[rs]k_(?:test\|live\|prod)_[A-Za-z0-9]{10,99}\b` | `sk_test_`, `sk_live_`, `rk_live_`, `rk_test_`, `sk_prod_` | L | S1, S9. **Never** match `pk_*`, which is publishable (S9) |
| `sendgrid` | `\bSG\.[\w-]{22}\.[\w-]{43}\b` | `sg.` | L | S11 (S1 has a looser `SG\.[\w=.-]{66}`) |
| `twilio` | `\bSK[0-9a-fA-F]{32}\b` + entropy | `sk` (case-sensitive check in the regex) | **M/H**: 32 hex chars after `SK` can collide with MD5-style digests in code. Consider requiring nearby `twilio` | S1, S11 |

### E. Structural and generic

| id | regex | keywords | FP | source |
|---|---|---|---|---|
| `private_key` | `(?i)-----BEGIN[ A-Z0-9_-]{0,100}PRIVATE KEY(?: BLOCK)?-----[\s\S]{64,}?-----END[ A-Z0-9_-]{0,100}PRIVATE KEY(?: BLOCK)?-----` | `-----begin` | L | S1, S11. Also accept JSON-escaped bodies, where the body contains literal `\n` (this is what service-account JSON pasted into a session looks like). The `[\s\S]` class already covers that. If a session is truncated, redact from `BEGIN` to the end of the message |
| `age_key` | `AGE-SECRET-KEY-1[0-9A-Z]{58}` | `age-secret-key-1` | L | S11 |
| `jwt` | `\beyJ[\w-]{10,}\.eyJ[\w-]{10,}\.[\w-]{10,}` | `eyj` | M. Docs and tests often contain sample JWTs, but they are still redacted, which is fine. **Use the keyword `eyj`, not gitleaks' `ey`**, or the prefilter fires on every "key"/"they" | S1, S11 |
| `url_credentials` | `\b[a-z][a-z0-9+.-]{1,20}://[^\s:/@]{1,64}:([^\s:/@]{3,128})@` | `://` | M (ports such as `user:8080@` are rare; placeholders such as `:password@` are handled by the placeholder list) | S11. Redact **only** the password group |
| `auth_header` | `(?i)\b(?:authorization\s*[:=]\s*(?:bearer\|basic\|token)\|bearer)\s+([\w.~+/=-]{16,})` | `bearer`, `authorization` | M | No direct S1 rule; standard HTTP. Covers `curl -H 'Authorization: Bearer …'` in shell output |
| `generic_assignment` | `(?i)\b([A-Z0-9_.-]{0,40}(?:api_?key\|secret\|token\|passw(?:or)?d\|pwd\|credentials?\|private_?key\|access_?key\|auth))\b["']?\s*(?:=\|:=\|:\|=>)\s*["'\x60]?([^\s"'\x60;,]{10,200})` + **entropy gate** | `key`, `secret`, `token`, `passw`, `pwd`, `credential`, `auth` | **H**: the main FP source. See the next section | Simplified from S1 `generic-api-key` (`entropy = 3.5`) and the S11 "random string in secret-like variable" approach |

That is 9 + 6 + 5 + 6 + 6 = 32 rule rows. Merging `sk_generic` into `openai`, or dropping `twilio`,
brings it to 30. Every specific vendor rule should win over `generic_assignment` when spans
overlap.

Deliberately **left out**:

- The other ~190 gitleaks rules, such as Shopify, Linear, Doppler and Databricks, which are rare
  in coding-agent transcripts. The table is data-driven, so they can be added from S1 later.
- `pk_*` and other public keys.
- Bare hex or base64 with no context. Git SHAs, sha256 digests, UUIDs and base64 images are
  everywhere in sessions.

## The entropy rule, precisely

This applies to the value group of `generic_assignment`, and also gates `sk_generic` and `twilio`.

1. **Length.** The value must be 10–200 chars. gitleaks uses `{10,150}`.
2. **Not all-alpha.** Reject values matching `^[A-Za-z_.-]+$`. This is the gitleaks generic
   allowlist and kills identifiers such as `token = getToken`.
3. **Not a placeholder or reference.** Reject when the lowercased value:
   - starts with `$`, `${`, `$(`, `%`, `<`, `{{`, `process.env`, `os.environ`, `env::`, or
     `os.getenv`; or
   - contains `xxx`, `***`, `…`, `your_`, `your-`, `changeme`, `example`, `placeholder`, `dummy`,
     `redacted`, or `<`…`>`; or
   - equals `true`, `false`, `null`, `none`, or `undefined`.

   The aigrep redaction marker `xxx…████████` matches this list, so redaction is idempotent.
   gitleaks keeps a much longer `stopwords` list (S1). Copy it if the FP rate needs it.
4. **Key-name allowlist.** Reject key names such as `public_key`, `publishable`, `key_id`,
   `secret_name`, `token_url`, `token_endpoint`, `csrf_token`, `keyboard`, `monkey`, and
   `max_tokens`/`num_tokens`/`token_count`.
   - The `*tokens` names are an AI-specific must: LLM configs constantly say
     `max_tokens: 4096`.
   - The rest is adapted from the gitleaks generic allowlist (S1).
5. **Entropy.** Shannon entropy of the value (bits/char over byte frequencies) must be:
   - **≥ 3.5** in the general case (gitleaks `generic-api-key`, S1);
   - **≥ 3.0** when the key is UPPER_SNAKE and the line looks like dotenv/export
     (`^\s*(export\s+)?[A-Z0-9_]+=`), since in that position the name is strong evidence.

   Max Shannon entropy is log2(len), so 3.5 needs at least 12 distinct chars. A 16-char
   random alnum string scores about 3.6–4.0, and an English-word password about 2.5–3.3.
6. **Known weakness.** Pure-hex values (≤ 4.0 bits max, about 3.7 typical for 32 hex) pass
   the 3.5 gate, so `SHA256=…` style assignments get redacted. The key-name filter in step 4
   is the defence, along with requiring a secret word in the key.
   - **Alternative:** ripsecrets' `p_random` (S11). It is a probability-of-randomness scorer
     using distinct-char count, a char-class binomial and a source-code bigram model, and is
     reportedly lower-FP.
   - It is MIT, so it can be copied. Note that its char-class helper appears to have an
     inclusive/exclusive bound mismatch, so test before copying.
   - Recommendation: start with Shannon (simple, explainable, gitleaks parity) and keep
     `p_random` as the upgrade path.

## Performance approach

- **Why not a plain `RegexSet`.** It answers only *which* patterns matched, never *where*. The
  regex docs say to re-run each matching `Regex` to get spans (S13). Redaction needs spans, so
  `RegexSet` alone always costs two passes.
- **Recommended pipeline** (the gitleaks `keywords` design, S1):
  1. An `aho_corasick::AhoCorasick` over about 40 lowercase keywords, built with
     `ascii_case_insensitive(true)` and `MatchKind::LeftmostFirst` or overlapping. One pass over
     the message maps hit keywords to candidate rule IDs (a bitset).
  2. For each candidate rule, run `Regex::captures_iter`. Rules are compiled once into a
     `LazyLock<Vec<Rule>>`.
  3. Apply the per-rule post-filters (allowlist, entropy, placeholder).
  4. Merge overlapping spans. A specific rule beats a generic one; when both are the same kind,
     the longest span wins. Then substitute.
- **Expected cost.** Most messages hit no keyword, or only the common generic keywords, so step 1
  dominates and Aho-Corasick runs at multiple GB/s with a SIMD prefilter.
  - The generic keywords (`key`, `token`) will hit often in code. That only enables the single
    `generic_assignment` regex, which is linear-time (the regex crate guarantees O(m·n)).
  - Expect redaction to be negligible next to JSON parsing and FTS5 insertion. **Benchmark it
    on a real corpus**: no numbers were measured here.
- **Optional shortcut.** A single `RegexSet::is_match` as a "does anything match at all" gate is
  an acceptable alternative to step 1. The docs note that `is_match` can stop early (S13).
  Aho-Corasick is cheaper and also tells you *which* rules to run.
- **Where to run it.** Run it once, at **index time**, on each message's text before it goes into
  SQLite/FTS5. Store the redacted text, plus `(start, len, rule_id)` spans if the reader needs
  them for styling. Reasons:
  - The cache DB doesn't hold secrets.
  - FTS `snippet()` can't leak them.
  - Searching for `sk-ant` finds the marker rather than the key.
  - Lists, the reader, export and `--json` all read already-redacted text, so render-time cost
    is zero.
- **Reveal** (plan modal) and **export with "keep secrets redacted" off** re-read the original
  message from the harness store. That is a read-only access, so it is consistent with the
  read-only principle.
- **Versioning.** Bump a `ruleset_version` in the index whenever rules change, to force a
  re-index.
- **JSON escaping.** Harness stores are mostly JSONL. Run the rules on the *decoded* string, not
  the raw JSON line. gitleaks' terminator class `(?:[\x60'"\s;]|\\[nr]|$)` exists precisely
  because it scans raw files. On decoded text plain `\b` suffices, except inside PEM blocks
  pasted as escaped JSON (see `private_key`).

## Crates and licences

| Crate / source | Licence | Use |
|---|---|---|
| `regex` | MIT OR Apache-2.0 | Rule regexes; `RegexSet` if a gate is wanted |
| `aho-corasick` | MIT OR Apache-2.0 | Keyword prefilter (it is already a dependency of `regex`) |
| gitleaks `config/gitleaks.toml` | **MIT** | Copy regexes and allowlists. Keep the copyright notice: put it in a `THIRD_PARTY_NOTICES` file or in a header comment above the rule table |
| ripsecrets (`src/lib.rs`, `src/matcher/p_random.rs`) | **MIT** | Copy prefix regexes and optionally `p_random`, with notice |
| Nosey Parker rules (YAML) | Apache-2.0 | Usable with NOTICE. Archived 2026-04, so don't depend on it as a crate |
| trufflehog detectors | **AGPL-3.0** | **Do not copy code or regex tables.** Use only as corroboration of public token formats; the formats themselves come from vendor docs |
| `vectorscan`/`hyperscan` bindings | BSD-3 (Vectorscan) | **Not recommended.** A heavy C++ build dependency for 30 rules, and it would complicate the three-OS `npx` release |

No maintained pure-Rust "gitleaks-rules" crate was found worth depending on. Vendoring about 30
regexes is simpler and keeps the ruleset reviewable.

## False-positive risks, ranked

1. **`generic_assignment` on non-secrets.** Hashes, UUIDs, base64 fixtures, `max_tokens: 4096`,
   `token: ${{ secrets.X }}`, `key: value-from-docs`. Mitigations are steps 2–4 of the entropy
   rule. This is the H-rated rule, and the one to tune against a real corpus.
2. **JWTs in docs and tests**, such as jwt.io samples. These are still redacted, which is
   harmless, but it makes a JWT someone is debugging hard to read. Reveal covers that case.
3. **`twilio` `SK` + 32 hex**, which collides with uppercase-prefixed MD5 digests. Gate it with
   entropy, or require the word `twilio` within about 40 chars, or drop the rule.
4. **`sk_generic`**. Any long `sk-…` slug, such as a generated identifier, gets redacted. It is
   medium risk and gated by entropy.
5. **AWS example keys** (`AKIAIOSFODNN7EXAMPLE` and `wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY`)
   appear everywhere in docs and tutorials. Allowlist the `EXAMPLE` suffix, as gitleaks does.
6. **Self-match.** aigrep's own source and tests contain these patterns, for example in sessions
   where an agent edits the ruleset. Redacting them is acceptable. The placeholder list keeps the
   `xxx…████████` marker from being re-redacted.
7. **False negatives worth knowing.** Plain-word passwords (entropy < 3.0), secrets split across
   lines or messages, and any vendor without a prefix. These are accepted limits of a local,
   offline, regex-only approach. ripsecrets' README makes the same point: local tools trade
   recall for having no verification.

## Open questions

- Confirm the Anthropic OAuth (`sk-ant-oat01-`) and Google OAuth (`ya29.`) prefixes against
  vendor docs or real samples. Neither appears in S1. The generalised `sk-ant-` rule catches the
  former anyway.
- Decide whether to validate the GitHub CRC32 checksum (S6). It is cheap and drops `gh?_` FPs to
  about zero, but those are already rare.
- Benchmark on a real multi-GB session corpus once the indexer exists. The performance claims
  above are design reasoning, not measurements.
