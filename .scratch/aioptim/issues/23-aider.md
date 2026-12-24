# 23: Aider

**What to build:** Read Aider (`aid`) in the behaviour tier, split from [07](07-other-harnesses.md). Its [research note](../research/harness-store-aider.md).

See the [spec](../spec.md) and `CONTRIBUTING.md`, "Adding a harness".

**Blocked by:** 02

**Status:** ready-for-human

- [x] Adapter registered and tested on a made-up store
- [x] Fields the store doesn't record stay empty, and the tier matches what it does record
- [x] The read-only test covers it
- [ ] Checked on a real session

## Comments

Aider moved from the behaviour tier to the tokens tier. The research note and the spec said it keeps chat
text only, but its source writes a rounded count of the tokens after each message. `docs/design/Main.dc.html`
still has it in the behaviour tier, because the design changes in its artifact first.

**Where it looks:** the current folder, the projects that other sessions were in, and the folders above them. It
never searches the home folder. So a project where only Aider was used is found once aioptim runs in it. The
scan now has a second step for this, `Adapter::in_projects`.

Everything is from Aider's open source, so nothing is second-hand. Two things are guesses:

- **Whether the cached tokens are in `sent`:** it depends on the provider, and the file doesn't say.
- **When a session ended:** only the start is recorded.

The adapter was also run on the history that Aider's maintainer publishes in its repository: it counts every
line with tokens. The last box stays open: there was no Aider session on the machine. To close it, run
`tools/scripts/count-tokens.mjs aider` in a project where Aider was used, and compare a few sessions.
