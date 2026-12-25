# A large database is cloned, or skipped

A database is read from a snapshot copy, so that aioptim never touches the store. Cursor keeps all its
sessions in one database that can be tens of GB, and every change to it means a new copy.

So the copy is a clone where the file system makes one (APFS, Btrfs, XFS): it takes no time and no
space, whatever the size. Elsewhere the database is copied in full up to 2 GB. A larger one is skipped,
and so is one of 64 MB or more that would leave less than 1 GB free. Sources says why.

## Considered options

- **Read the store itself, over a read-only connection.** Rejected: SQLite can still create `-wal` and
  `-shm` files beside it, and the promise is that a store is never written.
- **A setting for the limit.** Left out until someone needs it.

## Consequences

- A clone can't reach another disk. With `AIOPTIM_HOME` on another one, the limit applies.
- Windows always copies in full: the crate that clones calls its own Windows code untested.
- A skipped store keeps the numbers of earlier scans (ADR 0002), and is tried again when it changes.
