# 01: Tune the first six rules on real sessions

**What to do:** run `aioptim` on a machine with months of real sessions, and judge every finding. The limits in the rules are guesses until then, and the Claude Code adapter was written from notes and made-up sessions, not from a real one.

See the [spec](../spec.md).

**Blocked by:** none

**Status:** ready-for-human

- [ ] The tokens and dollars of a project are close to what Claude Code reports for it
- [ ] Every wrong finding is written down here, with why it is wrong
- [ ] `sources` reports no unreadable records
- [ ] Limits are changed where they need to be, each with a test
- [ ] `slow-command`: how much of the time is waiting for permission
- [ ] `cache-break` with no recorded cause: what the causes are
