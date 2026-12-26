# 02: Codex CLI and opencode

**What to build:** Read Codex CLI and opencode with every field the rules need, so both reach the full tier. opencode is the first SQLite store: port aigrep's snapshot copy (`crates/aigrep-core/src/adapters/snapshot.rs`) with it.

See the [spec](../spec.md).

**Blocked by:** 01

**Status:** resolved

- [x] Codex rollouts, including `.jsonl.zst` and `archived_sessions`
- [x] opencode databases, read from a snapshot copy
- [x] Tokens, cache, errors, times and line ranges checked on real sessions
- [x] A store with many sessions in one file is rescanned as a whole
- [x] The read-only test covers both

## Comments

Both adapters follow the source code of Codex (`f70b6e7`) and opencode (`09ff3e1`, `v1.19.6`), and are
tested on stores written by the tests. The third box is open: there was no Codex or opencode session
on the machine. To close it, on a machine that has some, run `tools/scripts/count-tokens.mjs codex` and
`opencode` as its header shows, then compare errors, times and line ranges of a few sessions with the
harness itself. What to look for is in the last section of both research notes.

### 2026-12-26: real-session check

Ran a scan into a temporary `AIOPTIM_HOME` against 2 Codex rollouts (13 calls, 2 models, one a
`guardian` subagent) and 2 opencode 1.19.6 SQLite sessions (46 calls), isolating opencode's live
database with `XDG_DATA_HOME` so the snapshot did not change between the scan and the count.

- `count-tokens.mjs` gave the same calls, input, output, cache read and cache write as aioptim for
  every model in both harnesses: 100% agreement, and 100% of the harnesses' own recorded totals.
  No unreadable records or warnings in `sources`.
- **Codex errors and times:** the failed `CommandExecution` (`exit_code` 128, `status` failed) became
  `Failed` with "Command denied by sandbox"; `exit_code` 0 became `Ok`. The adapter's times matched
  `CommandExecution.duration` (to the millisecond) and the `Wall time` in the output of `exec`
  calls (8.2 s against 8214 ms). The subagent rollout was attributed to its parent root.
- **opencode errors and times:** a bash call with `status` completed and `state.metadata.exit` 127
  became `Failed` with its error text; exit 0 became `Ok`. Start and end times matched
  `state.time{start, end}` on every tool part.
- **opencode line ranges:** 10 real reads matched `metadata.display{lineStart, lineEnd, totalLines}`
  and `input.offset`/`limit` exactly, including whole reads and paginated ranges against a 1556-line
  file. Codex records no read tool, so it has no line ranges to compare.

Still unobserved in these sessions: opencode v2 `state.error.type` refusals and v2 pruning of tool
results (`time.compacted` is a v1 field). Fixtures cover both.
