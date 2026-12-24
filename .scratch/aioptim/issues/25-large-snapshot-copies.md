# 25: Large databases are copied whole

**What to decide:** Cursor's `state.vscdb` can be tens of GB, and every change to it makes the next scan copy it whole before reading (`adapters/snapshot.rs`). That can fill the disk and break the speed budget. Found while building [17](17-cursor.md).

See the [spec](../spec.md): databases are read from a snapshot copy, and stores are never written.

**Blocked by:** none

**Status:** needs-triage

- [ ] Measured on a large database
- [ ] A scan never needs more free disk than there is, and says in Sources when it skips a store

## Options

- Clone the file where the file system can (APFS, Btrfs, XFS), and copy only otherwise.
- Copy only up to a size, then warn in Sources and skip.
- Read only the tables needed over a read-only connection. This needs a change to the promise in the spec.
