# 06: LLM retro and reports

**What to build:** `aioptim retro` and `aioptim report`, as the spec describes.

See the [spec](../spec.md).

**Blocked by:** 05

**Status:** ready-for-agent

- [ ] Runs through Claude Code, Codex CLI or opencode with tools off; exact flags checked in their docs
- [x] Shows what is sent and what it costs, and asks
- [x] Every finding it adds cites evidence it was given
- [x] Its own sessions are left out of every count
- [x] Reports as HTML, Markdown and JSON, with excerpts only on request

## Comments

- **No retro has run on a real harness.** It sends session text to a provider and spends the user's
  tokens, so only the user can start one. The tests use a fake harness. The flags are checked in the
  docs (ADR 0008), for Claude Code also in `claude --help`; Codex and opencode aren't installed here.
  So the first box stays open.
- To check it, for each of the three harnesses: run `aioptim retro <a small project> --with claude` (or
  `codex`, `opencode`), read what is sent, and say yes. It must end with "Retro done". Then
  `aioptim findings --project <it>` shows what it added, and `aioptim sources` must count no new
  session, also for opencode, which records one.
- Codex CLI can't turn all of its tools off. The dialog says so, and an answer that comes with a tool
  call is thrown away.
