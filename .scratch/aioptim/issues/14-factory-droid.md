# 14: Factory Droid

**What to build:** Read Factory Droid (`fdr`) in the tokens tier, split from [07](07-other-harnesses.md). Its [research note](../research/harness-store-factory-droid.md).

See the [spec](../spec.md) and `CONTRIBUTING.md`, "Adding a harness".

**Blocked by:** 02

**Status:** ready-for-human

- [x] Adapter registered and tested on a made-up store
- [x] Fields the store doesn't record stay empty, and the tier matches what it does record
- [x] The read-only test covers it
- [ ] Checked on a real session

## Comments

Droid is closed source, so the adapter follows its documentation and several tools that read real
sessions; the research note lists them. The last box is open: there was no Droid session on the
machine. To close it, run `tools/scripts/count-tokens.mjs droid` as its header shows, and answer the
questions at the end of the research note.
