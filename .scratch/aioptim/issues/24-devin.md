# 24: Devin

**What to build:** Read Devin (`dvn`) in the behaviour tier, split from [07](07-other-harnesses.md). Its [research note](../research/harness-store-devin.md).

See the [spec](../spec.md) and `CONTRIBUTING.md`, "Adding a harness".

**Blocked by:** 02

**Status:** ready-for-agent

- [x] Adapter registered and tested on a made-up store
- [x] Fields the store doesn't record stay empty, and the tier matches what it does record
- [x] The read-only test covers it
- [ ] Checked on a real session

## Comments

Devin moved from the behaviour tier to the tokens tier, because each request has its tokens.
`docs/design/Main.dc.html` still has it in the behaviour tier, because the design changes in its artifact first.

Only the place of the database, the names of the tools and the `command` of `exec` are in Devin's docs. **The rest
is second-hand**, from three open-source tools that read the store:

- the tables, the tree of messages and its main chain
- the tokens, and that the input leaves out the cached ones
- one `request_id` for each request and its retries
- `is_user_input` for a prompt, and `compactor` for a compaction

**Guesses, which no source shows for Devin:** the arguments `file_path`, `offset`, `limit`, `old_string`,
`new_string` and `patch`. If they are named otherwise, re-reads and undone edits are missed, and tokens are not
affected.

**Not recorded, as far as is known:** whether a tool failed, its exit code and when it ended. A tool with a result
counts as one that worked, so there are no findings from failed commands or slow ones.

Requests off the main chain count their tokens, but not their tools. If subagents are there, their work is not
looked at.

The last box is open: there was no Devin session on the machine. To close it, run
`tools/scripts/count-tokens.mjs devin` as its header shows, and go through the list at the end of the research note.
