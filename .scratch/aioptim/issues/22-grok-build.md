# 22: Grok Build

**What to build:** Read Grok Build (`grk`) in the behaviour tier, split from [07](07-other-harnesses.md). Its [research note](../research/harness-store-grok-build.md).

See the [spec](../spec.md) and `CONTRIBUTING.md`, "Adding a harness".

**Blocked by:** 02

**Status:** ready-for-human

- [x] Adapter registered and tested on a made-up store
- [x] Fields the store doesn't record stay empty, and the tier matches what it does record
- [x] The read-only test covers it
- [ ] Checked on a real session

## Comments

Grok Build moved from the behaviour tier to the tokens tier: its source (`2bdd1d6`, 1.0.45) shows that
`usage.json` has the tokens of each turn and model. `docs/design/Main.dc.html` still has it in the
behaviour tier, because the design changes in its artifact first.

Nearly every field is from that source. What rests on second-hand evidence, or on none:

- **`grok-4.7-build` priced as `grok-4.7`:** from another tool that reads these files.
- **Versions after 1.0.45**, which are closed source: the layout is taken to be the same. The same tool reads
  it up to 1.0.118. Version 2 is not confirmed, nor is its separate store for sessions in the background,
  which is not read.
- **Which tool a wait for permission belongs to:** Grok records only the tool's name, so it is worked out from
  the order.

The last box is open: there was no Grok Build session on the machine. To close it, run
`tools/scripts/count-tokens.mjs grok` as its header shows, and compare tools, errors and times of a few
sessions. What to look for is in the last section of the research note.
