# Corrections are compared by hashed groups of words

"Similar corrections in two sessions" asks to compare two texts, and the database holds none (ADR
0002). Comparing hashes of whole sentences only finds the ones that are word for word the same.

So a correction gets many small subjects: each group of 3 of its longest words, without common words
and endings (2 when it has 3 words or fewer). Two corrections match when they share a group. A pasted
text gets one subject for each block of 10 lines, thinned out by the smallest hash in each window, so
the same blocks are kept wherever the text starts.

`findings` then folds subjects that the same sessions share into one finding.

## Consequences

- It is about words, not meaning, so a repeated correction is always `possible`. The LLM retro can
  confirm it.
- Only English corrections are recognised, by words such as "don't", "instead of" and "I said".
- The first prompt of a session gives the task and is left out. So is what another agent wrote.
- These two rules hash without the project, so the same habit in two projects is one finding about
  the user's own setup.
