# What a session lacks is found with hashed facts

Some rules are about what never happens: a server nobody calls, a section of an agent file no session
needs, a doc nobody opens. No session shows that alone, and reading them all again for each report is
too slow. The setup also changes after the session was measured, so what to look for isn't known yet.

So each session keeps **facts**: the add-ons it loaded and used, the files and folders it touched and
the commands it ran, each as a hash (ADR 0002). A report reads the setup as it is now, hashes the
names in it and asks which sessions hold them.

## Consequences

- Only exact names can be asked for. A path is stored with each folder above it, so a section that
  names `src/api/` is used by a session that touched `src/api/user.rs`.
- A harness that doesn't record what it loads or uses says so with a fact of its own. Without the
  second there is no finding; without the first it is only `possible`.
- Hashing is not encryption: someone with the database can test whether a name they guess is in it.
- `reads` holds the files a session read whole, so a subagent can be compared with its parent.
