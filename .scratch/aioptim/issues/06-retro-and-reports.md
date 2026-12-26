# 06: LLM retro and reports

**What to build:** `aioptim retro` and `aioptim report`, as the spec describes.

See the [spec](../spec.md).

**Blocked by:** 05

**Status:** ready-for-human

- [ ] Runs through Claude Code, Codex CLI or opencode with tools off; exact flags checked in their docs
- [x] Shows what is sent and what it costs, and asks
- [x] Every finding it adds cites evidence it was given
- [x] Its own sessions are left out of every count
- [x] Reports as HTML, Markdown and JSON, with excerpts only on request

## Comments

- **No retro had run on a real harness when this was built.** It sends session text to a provider and spends the user's
  tokens, so only the user can start one. The tests use a fake harness. The flags are checked in the
  docs (ADR 0008), for Claude Code also in `claude --help`; Codex and opencode aren't installed here.
  So the first box stays open.
- To check it, for each of the three harnesses: run `aioptim retro <a small project> --with claude` (or
  `codex`, `opencode`), read what is sent, and say yes. It must end with "Retro done". Then
  `aioptim findings --project <it>` shows what it added, and `aioptim sources` must count no new
  session, also for opencode, which records one.
- Codex CLI can't turn all of its tools off. The dialog says so, and an answer that comes with a tool
  call is thrown away.
- **2026-12-25: checked with Claude Code** on three projects, the last two with 2.1.358. Each retro was saved with nothing
  dropped. `findings` shows two confirmed findings in one and a new one, `missing-access`, in another;
  the third got an empty answer. For the last two, `sources` counted no new session. Not seen
  yet: a dismissed finding, and a rewrite that comes back as a diff. The first box stays open for Codex
  CLI and opencode.
- **2026-12-26: checked with Codex CLI** 0.180.0 on this project. The retro ended with "Retro done" and one
  new finding, which `findings` shows; one answer that didn't keep to the format was left out. `sources`
  counted no new Codex session.
- **2026-12-26: opencode** 2.6.7 starts the retro as it should, but has given no answer yet. It runs in the
  temporary folder, archived, and `sources` doesn't count it. The runs found two bugs, both fixed: opencode
  takes its folder from `PWD`, which still named the user's project, and it prints its version as
  `opencode v2.6.7`, which aioptim couldn't read.
- **Why there is no answer:** opencode's free models refuse a retro, with "Free usage limit reached". It is
  not a quota: "Say OK" was answered by the default agent, and refused at the same moment for an agent with
  its own system prompt and no tools, which is what a retro needs. Ordinary sessions work with the same
  models. aioptim shows the error at once.
  The first box stays open until a retro with opencode ends with "Retro done". That needs a provider
  connected in opencode (`opencode auth`). The maintainer chose to release 1.0.0 without it; the README says
  that it is not checked.
