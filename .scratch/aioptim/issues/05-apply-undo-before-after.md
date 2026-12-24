# 05: Apply, undo, before and after

**What to build:** `aioptim fix`, `aioptim undo` and the before/after comparison, as the spec's *Fixes* and *Before and after* describe.

See the [spec](../spec.md).

**Blocked by:** 03

**Status:** ready-for-agent

- [x] A diff is confirmed first, and a file changed since is refused
- [x] Atomic write, backup, undo
- [x] Refuses to run without a terminal
- [x] Line endings and permissions are kept
- [x] Measured after 10 sessions: lower, no change or higher

## Comments

Checked by the tests and by driving the binary in a pseudo-terminal, on fake homes only. No fix was
applied to a real file, and no result was measured on real sessions.

**Also done here:** check fixes are written for husky and shared hook folders, pre-commit, hooks in
`package.json`, a `check` script or Make target that a hook or CI job runs, and GitHub Actions jobs that
already run the same tool. New lines go in `AGENTS.md` when there are several agent files, and Claude
Code's file gets `@AGENTS.md`.

**Limits to know:**

- After "no change", the stronger fix is a brief: which hook to write depends on the harness.
- A fix that is only a brief can't be marked as done, so it isn't measured.
- A setup with npm scripts or a Makefile, but no hook and no CI job, gets a brief.
- A session that was running when the fix was applied counts as before it.
- The owner of a replaced file and its hard links aren't kept.
