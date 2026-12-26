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

Scanned into a temporary `AIOPTIM_HOME`: 2 Codex rollouts (13 calls, 2 models, one a `guardian`
subagent) and 3 sessions of opencode 2.6.7 (28 calls, 39 tool calls). opencode's were read from a copy
of its database, so that it did not change between the scan and the count. One of the three was made for
this check, as the others had no failure and no refusal.

- **Tokens and cache:** `count-tokens.mjs` gave the same calls, input, output, cache read and cache
  write as aioptim for every model in both harnesses, without a warning. For Codex that is also 100% of
  its own totals. opencode's own total for a session is higher (input by 0.5%, output with reasoning by
  about 30%): it has tokens that no message records, probably of the request that writes the title.
  aioptim can't see those.
- **Codex errors and times:** the failed `CommandExecution` (`exit_code` 128, `status` failed) became
  `Failed` with "Command denied by sandbox"; `exit_code` 0 became `Ok`. The adapter's times matched
  `CommandExecution.duration` (to the millisecond) and the `Wall time` in the output of `exec`
  calls (8.2 s against 8214 ms). The subagent rollout was attributed to its parent root.
- **opencode errors:** a command with `metadata.exit` 2 and a read of a missing file became `Failed` with
  their text, and a command refused with `permission.rejected` became `Rejected`.
- **opencode times:** start, end and wait matched `time{created, ran, completed}` of the part.
- **opencode line ranges:** partial reads matched `offset` and `limit` (lines 101 to 150, 188 to 213, 1 to
  20), and the others are whole. Codex records no read tool, so it has no line ranges to compare.
- **Found and fixed:** the error `provider.free-limit` did not count as a usage limit, so a cache lost
  after it looked like a cache break.

Not seen: whether opencode records that it pruned a tool result.
