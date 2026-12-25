# 25: Large databases are copied whole

**What to decide:** Cursor's `state.vscdb` can be tens of GB, and every change to it makes the next scan copy it whole before reading (`adapters/snapshot.rs`). That can fill the disk and break the speed budget. Found while building [17](17-cursor.md).

See the [spec](../spec.md): databases are read from a snapshot copy, and stores are never written.

**Blocked by:** none

**Status:** resolved

- [x] Measured on a large database
- [x] A scan never needs more free disk than there is, and says in Sources when it skips a store

## Options

- Clone the file where the file system can (APFS, Btrfs, XFS), and copy only otherwise.
- Copy only up to a size, then warn in Sources and skip.
- Read only the tables needed over a read-only connection. This needs a change to the promise in the spec.

## Comments

The maintainer chose the first two options together, on 2026-12-25: [ADR 0009](../../../docs/adr/0009-a-large-database-is-cloned-or-skipped.md).

Measured on made-up Cursor databases, on Linux: a 3 GB one that the disk can clone is read in about a
second, a 0.5 GB one copied in full in 0.2 s, and one over the limit, or without enough free space, is
skipped at once with its reason in Sources. Not tried on macOS.
