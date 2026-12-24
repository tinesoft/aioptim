# A shell line is named after the part that works

Agents run long lines: `cat notes.md; python3 - <<EOF … EOF; cargo test 2>&1 | tail`. The harness
records one time and one output for the whole line. Named after its first program, a slow test run
became "Run less with `cat`" on real sessions.

So `slow-command` and `big-output` take the first part of the line that does more than prepare, show
or move files. A line with no such part is no finding: the model asked to read those files, and
telling it to write them to a file saves nothing. Time spent in `sleep` is subtracted, and a line that
polls for another job doesn't count.

## Considered options

- **Split the time between the parts.** Rejected: nothing records it, and aioptim doesn't guess.
- **Skip lines with several commands.** Rejected: most slow lines have several, so the rule would
  miss the test runs it is there to find.

## Consequences

- When a line has two slow parts, the first gets all the time. The finding is "possible", and says so.
- Files read with `cat` or `sed -n` cost tokens that no rule reports yet: `re-read` only sees reads the
  harness records as reads.
- `retry-loop` still names a line after its first program that isn't preparation. It has not fired on
  real sessions yet, so there is nothing to judge a change by.
- A new program that only shows files has to be added to `LIGHT` in
  `crates/aioptim-core/src/command.rs`, or it is taken for the work.
