# 19: Copilot CLI

**What to build:** Read Copilot CLI (`cpc`) in the tokens tier, split from [07](07-other-harnesses.md). Its [research note](../research/harness-store-copilot-cli.md).

See the [spec](../spec.md) and `CONTRIBUTING.md`, "Adding a harness".

**Blocked by:** 02

**Status:** ready-for-human

- [x] Adapter registered and tested on a made-up store
- [x] Fields the store doesn't record stay empty, and the tier matches what it does record
- [x] The read-only test covers it
- [ ] Checked on a real session

## Comments

- 2026-12-24: moved from the behaviour to the **tokens tier**, here, in the spec and in the code: the
  schema that comes with the CLI has the tokens of each call, and before that the sums of the session.
- 2026-12-24: **not checked on a real session**: there is none on the development machine. The fields come
  from that schema (1.0.124), the names of the tools and of what they are given from the CLI's code. To
  check a session, run `count-tokens.mjs copilot-cli`.
- 2026-12-24: known gaps. Without a record per call, tokens are only written when a session ends normally,
  and some versions leave out what was used before a compaction. `session-store.db` has a row per request
  that would fill both, but it is one database for all sessions: reading it is a ticket of its own.
- 2026-12-24: the log doesn't always say which tool started a subagent. With more than one, its kind can be
  missing.
- 2026-12-24: the sessions of Copilot's app, and those VS Code runs in the CLI, are in the same folder and
  count as Copilot CLI.
