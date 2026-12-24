# 05: Apply, undo, before and after

**What to build:** `aioptim fix`, `aioptim undo` and the before/after comparison, as the spec's *Fixes* and *Before and after* describe.

See the [spec](../spec.md).

**Blocked by:** 03

**Status:** ready-for-agent

- [ ] A diff is confirmed first, and a file changed since is refused
- [ ] Atomic write, backup, undo
- [ ] Refuses to run without a terminal
- [ ] Line endings and permissions are kept
- [ ] Measured after 10 sessions: lower, no change or higher
