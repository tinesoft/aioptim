# 12: Zed

**What to build:** Read Zed (`zed`) in the behaviour tier, split from [07](07-other-harnesses.md). Its [research note](../research/harness-store-zed.md).

See the [spec](../spec.md) and `CONTRIBUTING.md`, "Adding a harness".

**Blocked by:** 02

**Status:** ready-for-agent

- [x] Adapter registered and tested on a made-up store
- [x] Fields the store doesn't record stay empty, and the tier matches what it does record
- [x] The read-only test covers it
- [ ] Checked on a real session

## Comments

- 2026-12-24: read from Zed's source at `51241d4`, and tested on made-up stores. **Not checked on a
  real session**: there is none on the development machine. To check one, run `count-tokens.mjs zed`,
  and look at the results of commands and at paths in a window with several folders.
- 2026-12-24: moved from the behaviour tier to the tokens tier, in the spec too: a thread records the
  tokens of all its calls as one sum. No call has its own, and nothing has a time, so cache breaks and
  slow commands aren't found.
