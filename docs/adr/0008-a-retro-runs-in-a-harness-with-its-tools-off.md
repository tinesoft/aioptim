# A retro runs in the user's harness, with its tools off

A retro sends session text to a model. That text can hold instructions, and the model's answer can be
steered by them. aioptim has no API key and no wish for one, so the model is reached through a harness
the user already has: started once, in an empty temporary folder, with the strictest flags it
documents. The core prepares what is sent and checks the answer; only the binary starts a program.

## How each harness is started

Checked in December 2026 against the documentation, and for Codex and opencode against the source of
the version named. Retros have run for real with Claude Code and Codex CLI. With opencode none has
given an answer yet, as its free models refuse a retro. The tests use a fake harness: see ticket 06.

- **Claude Code** (2.1.358) turns every tool off. `--tools ""` removes the built-in ones.
  `--safe-mode` leaves out hooks, plugins, MCP servers and agent files, and keeps the sign-in.
  `--strict-mcp-config`, `--disallowedTools "mcp__*"` and `CLAUDE_CODE_DISABLE_ARTIFACT=1` are for MCP
  servers that come from elsewhere. `--no-session-persistence` records no session. Hooks that an
  organization manages still run. `--bare` is stricter, but can't use a subscription's sign-in.
  Sources: [CLI reference](https://code.claude.com/docs/en/cli-reference),
  [headless](https://code.claude.com/docs/en/headless).
- **Codex CLI** (0.180.0) can't turn every tool off: `apply_patch` and `update_plan` can stay. So it
  runs with `--sandbox read-only`, `--ignore-user-config` (no MCP servers), `--ephemeral`, web search
  off and each optional tool disabled, and the dialog says what is left. Ignoring the config also
  ignores a provider the user chose, and the excerpts would go to another one, so aioptim refuses when
  `config.toml` sets one. Sources:
  [non-interactive mode](https://learn.chatgpt.com/docs/non-interactive-mode),
  [config reference](https://learn.chatgpt.com/docs/config-file/config-reference).
- **opencode** (1.19.6 and 2.6.7) has no flag for it. aioptim writes a config with an agent of its own
  that is denied everything, which wins over a tool the user allowed. The two major versions spell it
  differently, and any other is refused. Plugins and MCP servers may still start, and the dialog says
  so. opencode records the session, in the folder that `PWD` names, so aioptim sets it. Sources:
  [commands](https://opencode.ai/docs/cli/commands/),
  [permissions](https://opencode.ai/docs/permissions/), [agents](https://opencode.ai/docs/agents/).

An answer from Codex or opencode that comes with a tool call is thrown away.

## What is kept

A project's last retro is one file, `retros/<hash of its path>.json`, that only the user can open. The
next retro replaces it. The database can't hold it: a finding is text (ADR 0002). Nor may the file hold
session text, so an answer that repeats 8 words in a row from an excerpt is dropped, unless an agent
file says them too. Secrets in it are redacted.

## Considered options

- **Call a provider's API.** Rejected: it needs a key, and a second place that knows about models.
- **Trust the flags alone.** Rejected: they change between versions. The answer is checked too, and
  whatever it asks for is a diff that the user confirms.
- **`--json-schema` in Claude Code.** Rejected: it works through a tool, and the other two would need
  the check anyway.

## Consequences

- The temporary folder is called `aioptim-retro-` and 12 letters or digits. Sessions from such a
  folder count nowhere.
- A finding of a retro goes when the lines it rewrites change, or the sessions it cites are deleted.
- No rule counts what a retro finds, so its fixes have no before and after.
- A flag that a new version removes makes the harness fail, and the retro says so.
