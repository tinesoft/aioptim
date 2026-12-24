# 18: Copilot VS Code

**What to build:** Read Copilot VS Code (`cpv`) in the tokens tier, split from [07](07-other-harnesses.md). Its [research note](../research/harness-store-copilot-vscode.md).

See the [spec](../spec.md) and `CONTRIBUTING.md`, "Adding a harness".

**Blocked by:** 02

**Status:** ready-for-human

- [x] Adapter registered and tested on a made-up store
- [x] Fields the store doesn't record stay empty, and the tier matches what it does record
- [x] The read-only test covers it
- [ ] Checked on a real session

## Comments

- 2026-12-24: **Not checked on a real session**: there is none on the development machine. The fields come
  from the source of VS Code and Copilot. To check a session, run `count-tokens.mjs copilot-vscode`.
- 2026-12-24: tokens are **too low** for most requests. VS Code records the output of all calls of a
  request, but the input of the last call only, and not how much of it was cached. `modelTotals` has it
  all, but only sessions of its agent host get that, and VS Code doesn't save those as files. The numbers
  count in a session's cost and no rule reads them.
- 2026-12-24: a request the user stopped, and what a subagent ran, only have what VS Code shows: commands
  with their result and times, but not which file a read was for.
- 2026-12-24: sessions VS Code runs in the Copilot CLI are in `~/.copilot`, so ticket 19 reads them.
  Which add-ons were used isn't reported.
