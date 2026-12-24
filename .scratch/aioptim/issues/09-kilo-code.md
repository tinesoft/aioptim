# 09: Kilo Code

**What to build:** Read Kilo Code (`kil`) in the tokens tier, split from [07](07-other-harnesses.md). Its [research note](../research/harness-store-kilo-code.md).

See the [spec](../spec.md) and `CONTRIBUTING.md`, "Adding a harness".

**Blocked by:** 02

**Status:** ready-for-agent

- [x] Adapter registered and tested on a made-up store
- [x] Fields the store doesn't record stay empty, and the tier matches what it does record
- [x] The read-only test covers it
- [ ] Checked on a real session

## Comments

- 2026-12-24: read from Kilo Code's source, `078033f` and the archived extension `ae046ac`, and tested
  on made-up stores. **Not checked on a real session**: there is none on the development machine. To
  check one, run `count-tokens.mjs kilo-code`, and look at the exit codes, the read ranges and the times.
