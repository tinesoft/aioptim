# 16: Vibe

**What to build:** Read Vibe (`vib`) in the tokens tier, split from [07](07-other-harnesses.md). Its [research note](../research/harness-store-mistral-vibe.md).

See the [spec](../spec.md) and `CONTRIBUTING.md`, "Adding a harness".

**Blocked by:** 02

**Status:** ready-for-agent

- [x] Adapter registered and tested on a made-up store
- [x] Fields the store doesn't record stay empty, and the tier matches what it does record
- [x] The read-only test covers it
- [ ] Checked on a real session

## Comments

Vibe moved from the behaviour tier to the tokens tier: its source (`41cad90`, v3.2.9) shows that it
records the sum of a session's tokens, as Factory Droid does. `docs/design/Main.dc.html` still has it
in the behaviour tier, because the design changes in its artifact first.

The last box is open: there was no Vibe session on the machine. To close it, run
`tools/scripts/count-tokens.mjs vibe` as its header shows, and compare tools, errors and times of a few
sessions, of version 2 as well. What to look for is in the last section of the research note.
