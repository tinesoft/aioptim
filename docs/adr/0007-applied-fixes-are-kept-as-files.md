# Applied fixes are kept as files, beside the database

Undo needs each changed file as it was, and before/after needs to know what was applied, when and for
which finding. A finding's title can name a file or a command, which the database may not hold (ADR
0002), and a backup holds whole files.

So each applied fix has a folder, `backups/<fix>/`, with the files before and after and one
`fix.json`. It is written before the files are changed. Undo deletes the folder. Nothing about a fix
is in the database: its rates are counted from the sessions there, by rule and hashed subject.

## Considered options

- **A table in the database, with the files beside it.** Rejected: a crash between the two writes
  leaves a fix that can't be undone, or a backup nobody knows of.
- **Undo restores the whole backup.** Rejected for a file edited since: `~/.claude.json` changes
  every few minutes, and an old copy would lose all of it. The two versions are merged, so only the
  fix is taken back. When the same lines were edited, the backup wins, and the diff says so first.

## Consequences

- The folders hold text the user wrote, secrets included, so only the user can open them. That text
  is a copy of the user's own files, never of a session.
- A setup problem has no hits to count. Its rate is 1 in every session until the rule no longer finds
  it.
- Deleting `backups/` by hand loses undo and before/after, and nothing else.
