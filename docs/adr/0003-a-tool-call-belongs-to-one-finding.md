# A tool call belongs to one finding

One command can be slow, print 14k tokens and fail in a loop. If three rules each claimed it, the
savings would add up to more than was spent, and "up to 25% fewer tokens" would be wrong.

So the rules run in a fixed order and each call goes to the first that claims it: retry loop,
re-read, whole read, big output, slow command, late check, edit and revert, empty search, long search.
The order puts the most specific cause first: making a command stop failing also removes its output
and its run time. The other rules don't claim calls, because they count tokens no tool result holds:
a cache written again, a request that could have been left out, a line in an agent file.

## Consequences

- A finding can look smaller than its problem, when an earlier rule took some of its calls.
- A new rule needs a place in the order (`rules::detect` in `crates/aioptim-core/src/rules/mod.rs`).
