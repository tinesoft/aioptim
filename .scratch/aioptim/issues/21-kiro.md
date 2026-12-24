# 21: Kiro

**What to build:** Read Kiro (`kir`) in the behaviour tier, split from [07](07-other-harnesses.md). Its [research note](../research/harness-store-kiro.md).

See the [spec](../spec.md) and `CONTRIBUTING.md`, "Adding a harness".

**Blocked by:** 02

**Status:** ready-for-human

- [x] Adapter registered and tested on a made-up store
- [x] Fields the store doesn't record stay empty, and the tier matches what it does record
- [x] The read-only test covers it
- [ ] Checked on a real session

## Comments

Kiro stays in the behaviour tier. The spec said it might move up, because it has usage records: they hold
credits, and no store has a count of tokens.

Read: the store that version 3 of the command line and version 1 of the editor share, and the files and the
database of the older command line. Not read: version 0 of the editor, whose tools are barely described.

What rests on second-hand evidence, because Kiro is closed source:

- **Everything in the shared store** (`messages.jsonl`, `session.json`, `sub-executions/`): from three tools that read
  real ones. The names of the arguments of its tools are the weakest part: only `path` was seen.
- **The files of version 2:** the records are second-hand, and the tools' arguments come from the newer
  `crates/agent` in the open source of Amazon Q Developer CLI.
- **The table `conversations_v2`:** second-hand. The table `conversations`, and what a row holds, are from that source.

The last box is open: there was no Kiro session on the machine. What to look for is in the last section of
the research note.
