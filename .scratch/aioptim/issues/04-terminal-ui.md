# 04: Terminal UI

**What to build:** Build the approved design (`docs/design/Main.dc.html`) with ratatui, porting aigrep's canvas, theme and modal code. `aioptim` without a command opens it.

See the [spec](../spec.md).

**Blocked by:** 02, 03

**Status:** ready-for-agent

- [x] Fixes, finding, spend, sessions, before/after, sources and settings
- [x] Both themes, three accents, mouse and keyboard as in the design
- [x] Usable while the first scan runs
- [x] Snapshots of every screen in both themes

## Comments

- Looked at on real Claude Code sessions, the only ones on this machine. The first frame came in under 30 ms on an empty database and in about 1 ms on a filled one, and the screens stayed responsive while the sessions were read.
- For ticket 06: `r` (retro) and `x` (report) say they aren't available, and are left out of the hints and the help. The "Retro runs with" setting shows no values. They plug in at `App::press` (`app/mod.rs`), `App::choices` (`app/settings.rs`), `left_hints` (`ui/chrome.rs`) and `ACT` (`ui/modals.rs`).
- Not in the design, to add to the artifact: the question before the price download, the undo dialog, the list of screens without the retro and the report, lists that scroll, an `other` colour in the session's timeline, `—` for unknown turns, and the message for a terminal under 100×30.
