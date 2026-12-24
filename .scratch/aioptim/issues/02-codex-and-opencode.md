# 02: Codex CLI and opencode

**What to build:** Read Codex CLI and opencode with every field the rules need, so both reach the full tier. opencode is the first SQLite store: port aigrep's snapshot copy (`crates/aigrep-core/src/adapters/snapshot.rs`) with it.

See the [spec](../spec.md).

**Blocked by:** 01

**Status:** ready-for-agent

- [x] Codex rollouts, including `.jsonl.zst` and `archived_sessions`
- [x] opencode databases, read from a snapshot copy
- [ ] Tokens, cache, errors, times and line ranges checked on real sessions
- [x] A store with many sessions in one file is rescanned as a whole
- [x] The read-only test covers both

## Comments

Both adapters follow the source code of Codex (`f70b6e7`) and opencode (`09ff3e1`, `v1.19.6`), and are
tested on stores written by the tests. The third box is open: there was no Codex or opencode session
on the machine. To close it, on a machine that has some, run `tools/scripts/count-tokens.mjs codex` and
`opencode` as its header shows, then compare errors, times and line ranges of a few sessions with the
harness itself. What to look for is in the last section of both research notes.
