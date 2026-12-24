# 02: Codex CLI and opencode

**What to build:** Read Codex CLI and opencode with every field the rules need, so both reach the full tier. opencode is the first SQLite store: port aigrep's snapshot copy (`crates/aigrep-core/src/adapters/snapshot.rs`) with it.

See the [spec](../spec.md).

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Codex rollouts, including `.jsonl.zst` and `archived_sessions`
- [ ] opencode databases, read from a snapshot copy
- [ ] Tokens, cache, errors, times and line ranges checked on real sessions
- [ ] A store with many sessions in one file is rescanned as a whole
- [ ] The read-only test covers both
