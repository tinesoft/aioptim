# Numbers outlive the sessions, and hold no text

Claude Code deletes transcripts after 30 days by default. Measuring whether a fix worked needs the
rate from before it, so aioptim keeps its own numbers for each session after the session is gone.
aigrep does the opposite: its index forgets deleted sessions.

Keeping something the user believes is deleted is only acceptable if it says nothing about what was
said. So the database holds numbers, project paths, session ids and store file paths, but no
session text, command, file name or prompt. A hit's subject (a file, a command) is stored as a hash.

## Consequences

- To show a finding, aioptim reads one of its sessions again from the store and runs the rules on
  it. A finding whose sessions are all deleted can't be shown, though its numbers still count.
- Changing how a rule names its subject, or how an adapter reads a session, means bumping
  `READER_VERSION` in `crates/aioptim-core/src/db.rs`. Files are then read again; sessions already
  deleted keep the numbers the old version gave them.
- A database such as opencode's holds many sessions. It is read again as a whole when it changes,
  and a session that is no longer in it keeps its numbers. So does one in a file that can't be read
  any more, because it is damaged or in a new format.
- Reading a database makes a snapshot copy in aioptim's data folder, which does hold text. It is
  deleted after the read; a scan deletes copies over an hour old, left by a process that was killed.
- `crates/aioptim-core/tests/findings.rs` checks that no session text reaches the database.
