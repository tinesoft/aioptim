# 01: Tune the first six rules on real sessions

**What to do:** run `aioptim` on a machine with months of real sessions, and judge every finding. The limits in the rules are guesses until then, and the Claude Code adapter was written from notes and made-up sessions, not from a real one.

See the [spec](../spec.md).

**Blocked by:** none

**Status:** resolved

- [x] The tokens and dollars of a project are close to what Claude Code reports for it
- [x] Every wrong finding is written down here, with why it is wrong
- [x] `sources` reports no unreadable records
- [x] Limits are changed where they need to be, each with a test
- [x] `slow-command`: how much of the time is waiting for permission
- [x] `cache-break` with no recorded cause: what the causes are

## Results

Run on 2026-12-24 on 204 transcripts (58 sessions and 146 subagents, 16 days, Claude Code 2.1.341 to 2.1.356). The maintainer judged the findings.

### Tokens and dollars

- An independent count of the largest project gives the same calls, output and cache tokens for each model.
- The bundled prices give the same Opus cost as Claude Code's own `cost-state` records ($388).
- In the 43 sessions with a `cost-state` and no responses copied from another session, the transcripts come within 2% of Claude Code's own Opus cost ($271 against $267; some went on after their last `cost-state`). Forked and resumed sessions can't be compared one by one, because their `cost-state` and their copied lines cover different spans.
- Claude Code also counts Haiku requests that it doesn't write to the transcript. They cost about $1 in all.

### Wrong findings, and why

| Finding | Why it was wrong | Change |
| --- | --- | --- |
| `slow-command` on `cat`, `python3`, `sed` | The line was named after its first program. A test, lint or commit later in the line took the time | Named after the first part that does real work (ADR 0004) |
| `slow-command` on `until grep` | The agent was waiting for its own background job: the largest group of slow commands | Loops that poll with `sleep`, and watching a CI run, don't count. The time of any other `sleep` is subtracted |
| `slow-command` on `cargo fmt` (seen while tuning) | The formatter is quick; what follows it is not | Formatters are skipped |
| `cache-break`, "Keep the session's setup unchanged" | 10 of 11 came after a usage limit. The other cache was 294 s old when measured from the end of the last answer | Breaks after a usage limit don't count, and the age is measured from when the last call was sent |
| `big-output` on `cat`, `sed`, `grep`, `git diff`, `for f` | The size was right, but the model asked to read those files | Commands that only show files or diffs don't count |
| `big-output` on `WebFetch` | Its output can't go to a file | The fix is to fetch a smaller page |
| `big-output` on an MCP file read | Often a page of instructions that is needed whole | Marked "possible" |

The adapter also read some things wrongly, with no finding to show for it: a command the harness blocked counted as failed, files changed by a shell command didn't count as edits, and the text of a heredoc was taken for commands.

### Limits

The numbers in the rules stay the same. The size of a result changed: a token is 2.4 characters, not 4, so 10k tokens is now 24,000 characters. Claude Code cuts shell output at 30,000 characters, so with the old estimate `big-output` could never fire on a command.

### The two questions

- **Waiting for permission** is small: 73 s of 3,414 s, in the 20 slow commands with a `call-started` record. The adapter now starts the clock there. Older sessions lack the record, so the finding stays "possible".
- **A cache break with no recorded cause** came after a usage limit, or probably from a cache at the end of its five minutes. None is left in these sessions.

### Not proven yet

- `re-read`, `retry-loop` and `stale-line` found nothing here, right or wrong.
- `re-read` only sees the `Read` tool. These sessions have 138 `Read` calls and 7,220 shell calls, many of them `cat` or `sed -n`.
- When a line holds several slow commands, all its time goes to the first.
- A subagent started by a teammate message shows the raw `<teammate-message>` tag as its title.
