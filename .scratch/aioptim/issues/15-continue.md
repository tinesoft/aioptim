# 15: Continue

**What to build:** Read Continue (`cnt`) in the tokens tier, split from [07](07-other-harnesses.md). Its [research note](../research/harness-store-continue.md).

See the [spec](../spec.md) and `CONTRIBUTING.md`, "Adding a harness".

**Blocked by:** 02

**Status:** ready-for-human

- [x] Adapter registered and tested on a made-up store
- [x] Fields the store doesn't record stay empty, and the tier matches what it does record
- [x] The read-only test covers it
- [ ] Checked on a real session

## Comments

The adapter follows Continue's source (`5522c6f`). The last box is open: there was no Continue session
on the machine. To close it, run `tools/scripts/count-tokens.mjs continue` as its header shows, on
sessions of the command line and of an editor. What to look for is in the last section of the
research note.
