# 13: Qwen Code

**What to build:** Read Qwen Code (`qwn`) in the tokens tier, split from [07](07-other-harnesses.md). Its [research note](../research/harness-store-qwen-code.md).

See the [spec](../spec.md) and `CONTRIBUTING.md`, "Adding a harness".

**Blocked by:** 02

**Status:** ready-for-human

- [x] Adapter registered and tested on a made-up store
- [x] Fields the store doesn't record stay empty, and the tier matches what it does record
- [x] The read-only test covers it
- [ ] Checked on a real session

## Comments

The adapter follows the source of Qwen Code (`1199ed4`, v0.31.1) and the sample sessions in its repo.
The last box is open: there was no Qwen Code session on the machine. To close it, run
`tools/scripts/count-tokens.mjs qwen` as its header shows, and compare errors, times and line ranges of
a few sessions. What to look for is in the last section of the research note.
