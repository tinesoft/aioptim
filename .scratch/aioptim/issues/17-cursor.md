# 17: Cursor

**What to build:** Read Cursor (`cur`) in the tokens tier, split from [07](07-other-harnesses.md). Its [research note](../research/harness-store-cursor.md).

See the [spec](../spec.md) and `CONTRIBUTING.md`, "Adding a harness".

**Blocked by:** 02

**Status:** ready-for-human

- [x] Adapter registered and tested on a made-up store
- [x] Fields the store doesn't record stay empty, and the tier matches what it does record
- [x] The read-only test covers it
- [ ] Checked on a real session

## Comments

- 2026-12-24: **Not checked on a real session**: there is none on the development machine. Cursor is
  closed source, so **every field rests on second-hand evidence**, from other tools that read these
  stores. The research note says which. The weakest: whether `inputTokens` has the cached tokens in it,
  and that results in the renamed app's chats look like those of the CLI. To check a session, run
  `count-tokens.mjs cursor`, and look at the results of commands and at the project of each chat.
- 2026-12-24: three stores are read: the editor's, the CLI's, and the one the app has used since it became
  Grok Build on 2026-11-30, which the note didn't have. Only the editor's has tokens, and versions of 2026
  mostly write zeros there, so many chats show none.
- 2026-12-24: known gaps. A compaction in the editor isn't recorded in a place we know, so a file read
  again after one can count as a re-read. Which add-ons were used isn't recorded. The wait for the user to
  allow a command isn't reported, since when it was asked isn't sure.
- 2026-12-24: `state.vscdb` can be tens of GB, and is copied whole each time it changed, as every
  database is (ADR 0002). On such a machine a scan needs that much free disk.
