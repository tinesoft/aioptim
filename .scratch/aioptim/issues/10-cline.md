# 10: Cline

**What to build:** Read Cline (`cln`) in the tokens tier, split from [07](07-other-harnesses.md). Its [research note](../research/harness-store-cline.md).

See the [spec](../spec.md) and `CONTRIBUTING.md`, "Adding a harness".

**Blocked by:** 02

**Status:** ready-for-agent

- [x] Adapter registered and tested on a made-up store
- [x] Fields the store doesn't record stay empty, and the tier matches what it does record
- [x] The read-only test covers it
- [ ] Checked on a real session

## Comments

- 2026-12-24: read from Cline's source, `9989d14` and the older extension `7761370`, and tested on
  made-up stores. **Not checked on a real session**: there is none on the development machine. To check
  one, run `count-tokens.mjs cline` on a session of the CLI and on an older task, and look at the
  results of commands and reads.
