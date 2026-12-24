# 20: Antigravity

**What to build:** Read Antigravity (`agy`) in the tokens tier, split from [07](07-other-harnesses.md). Its [research note](../research/harness-store-antigravity.md).

See the [spec](../spec.md) and `CONTRIBUTING.md`, "Adding a harness".

**Blocked by:** 02

**Status:** ready-for-human

- [x] Adapter registered and tested on a made-up store
- [x] Fields the store doesn't record stay empty, and the tier matches what it does record
- [x] The read-only test covers it
- [ ] Checked on a real session

## Comments

- 2026-12-24: moved from the behaviour to the **tokens tier**, here, in the spec and in the code: the
  conversation's database has the tokens of each answer, which the research note didn't know.
- 2026-12-24: **not checked on a real session**: there is none on the development machine, and Antigravity is
  closed source. **Second-hand**, from what codeburn and antigravity-session-export read: every table, every
  number of a field, the statuses and kinds of steps, tokens, models, times, exit codes, the link to a parent.
  From Google's documentation: the names of today's tools, what they are given, and the line
  `Command exited with code N.`. To check a session, run `count-tokens.mjs antigravity`.
- 2026-12-24: known gaps. Conversations of older versions (`.pb`) are encrypted; Sources says so once per
  folder, and nothing decrypts them. `transcript.jsonl` is not read. Titles in `conversation_summaries.db` are
  not read either: the title is the first prompt. The two texts of an edit are only known for `edit_file`, so
  edits taken back are not seen in versions with `replace_file_content`. The wait for the user, the kind of
  subagent and add-ons are not reported.
- 2026-12-24: a fork's copied answers count once, but not always the attempts that failed and the summaries it
  copied: they have no id of their own.
- 2026-12-24: when a version gives only an internal model name (`MODEL_PLACEHOLDER_…`), the model stays unknown
  and has no price. Google can point such a name at another model.
