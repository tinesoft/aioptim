# A tool call belongs to one finding

One command can be slow, print 14k tokens and fail in a loop. If three rules each claimed it, the
savings would add up to more than was spent, and "up to 25% fewer tokens" would be wrong.

So the rules run in a fixed order and each call goes to the first that claims it: retry loop,
re-read, whole read, big output, slow command, late check, edit and revert, empty search, long search.
The order puts the most specific cause first: making a command stop failing also removes its output
and its run time.

The other rules don't claim calls, but they can count the same tokens. A marathon carries the big
outputs that came before it. A request that could have been left out would have sent them again too.
So the tokens of findings are never simply added up:

- When a session is read, the database keeps for each pair, or three, of its hits what they both
  count (`rules/overlap.rs`). These are numbers, as ADR 0002 asks. They are exact for any choice of
  findings, so a dismissed or applied one doesn't change the others.
- A line of an agent file that two findings remove counts for the first one only.
- What a subagent read too much is counted only as far as its other hits didn't take it.
- A cheaper model saves its share of what is left after all other fixes.
- The time saved in a session is at most the time it was active.

`findings/total.rs` adds them up, for each project and for all of them. A cache that is written again
never overlaps with text that is read again: a hit of the first counts only what writing costs more.

## Consequences

- A finding can look smaller than its problem, when an earlier rule took some of its calls.
- A total can be smaller than the sum of its findings.
- A new rule needs a place in the order (`rules::detect` in `crates/aioptim-core/src/rules/mod.rs`),
  and says which text or which calls it counts (`Hit::text`, `Hit::context`).
- A front end shows `ProjectReport::saving` and `Report::saving`, and never adds findings up itself.
