<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/images/aioptim-tagline-dark.svg">
  <img alt="aioptim: spend less on every AI session" src="assets/images/aioptim-tagline.svg" width="600">
</picture>

[![CI](https://github.com/tinesoft/aioptim/actions/workflows/ci.yml/badge.svg)](https://github.com/tinesoft/aioptim/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

</div>

AI Optimizer (`aioptim`) reads the AI coding sessions stored on your machine and shows, for each
project, what to change to use fewer tokens, spend less and wander less. Every finding comes with
the sessions behind it, an estimated saving and a fix.

```text
~/code/billing-api
5 sessions · 738k tokens · $2.95 at API prices · 42m active

  ▲ high    Stop re-reading db/schema.sql
            re-read · 5 sessions · saves up to 324k tokens (43.9%)
            The same lines are read again and again in one session, with no change in between.
            Fix (pointer in CLAUDE.md): Tell the agent how to find its way in this file.
            + `db/schema.sql`: search it for the part you need, then read only those lines.
            2026-12-10  cla  read 5×  retry with backoff
```

> [!NOTE]
> **Early version.** It reads Claude Code, Codex CLI, opencode, Kilo Code, Qwen Code, goose, Factory
> Droid, Cline, Continue, Cursor, Copilot in VS Code and in its CLI, Grok Build, Vibe, Kiro,
> Antigravity, Zed and Aider, shows findings and applies their fixes. Only Claude Code is checked on
> real sessions, and no retro has run on a real harness yet. The other harnesses come next: see the
> [spec](.scratch/aioptim/spec.md). It is not on npm or crates.io yet.

## Install

From source, with [Rust](https://rustup.rs) 1.94 or newer:

```sh
git clone https://github.com/tinesoft/aioptim.git
cd aioptim
cargo install --path crates/aioptim
```

## Use

```sh
aioptim                                  # open the terminal UI
aioptim findings                         # what to change, in every project, as text
aioptim findings --project .             # only this project
aioptim findings --since 90d             # look back further (or: --since all)
aioptim findings --min-sessions 3        # ask for more evidence
aioptim findings --json                  # one finding per line, for scripts
aioptim fix <finding>                    # show the change, then write it after a yes
aioptim undo                             # the fixes you applied, and whether they worked
aioptim undo <fix>                       # take one back, after a yes
aioptim retro .                          # have a model judge what the rules can't, after asking
aioptim report .                         # write a report: --format html, md or json
aioptim sources                          # each harness, and what it lets aioptim find
aioptim prices                           # the date of the model prices
aioptim prices update                    # download newer ones, after asking
```

In the terminal UI, `1` to `4` change the view (fixes, spend, sessions, before and after), `enter`
opens a finding, `a` shows what its fix changes and asks before it writes, `u` takes a fix back, `r`
runs a retro, `x` writes a report, and `?` lists every key. The mouse works too. It needs 100×30 cells, and is usable while it reads your
sessions for the first time.

## What it finds

| Rule           | Fires when                                                                                    |
| -------------- | --------------------------------------------------------------------------------------------- |
| `re-read`      | The same lines of a file are read 3 or more times in a session, with no change in between     |
| `big-output`   | One tool result is over 10k tokens, unless the command only shows files or diffs              |
| `cache-break`  | Most of the cached context is written again before the cache expired, as after a model change |
| `retry-loop`   | The same command fails 3 or more times with the same error, with no edit in between           |
| `slow-command` | A command over 60 seconds runs 3 or more times in a session; waiting for a job doesn't count  |
| `stale-line`   | `CLAUDE.md` or `AGENTS.md` names a path that doesn't exist                                    |

A finding needs 2 sessions from the last 30 days, or one that wasted 5% of the project's tokens or
time on its own.

**Savings are estimates.** Tokens are weighted by price, because a cached token costs far less than
a fresh one. Harnesses don't record the size of each tool result, so it is estimated from its text.
Dollars are API prices, not what a subscription costs you.

## Your data

- **Session stores are only read.** A project or your own setup changes only when you say yes to the
  diff that aioptim shows. aioptim never commits to Git.
- **Every fix can be undone.** The files are backed up first, in aioptim's own folder. Undoing keeps
  what you edited since, and says so when it can't.
- **No network**, except when you update the prices or run a retro. Both ask first.
- **A retro sends excerpts of your sessions** to the provider of the harness you run it with: Claude
  Code, Codex CLI or opencode. It shows what and about how much first, replaces secrets, and gives the
  model no way to change your files.
- **A report has no session titles or excerpts** unless you add `--evidence`.
- **Numbers only.** aioptim keeps numbers about each session after your harness deletes it, but no
  session text, command or prompt.
- **Secrets are redacted** in everything it shows.

The database is in your platform's data directory (`~/.local/share/aioptim` on Linux,
`~/Library/Application Support/aioptim` on macOS, `%APPDATA%\aioptim` on Windows). `AIOPTIM_HOME`
moves it, and the settings, elsewhere.

## Settings

`~/.aioptim/config.toml`, which the settings screen (`s`) writes too; every line is optional:

```toml
since_days = 30            # how far back to look; 0 for everything
min_sessions = 2           # how many sessions must show a problem
subscriptions = ["cla"]    # harnesses you pay by subscription: shows no dollars; or "all"
ignored = ["1a2b3c4d"]     # findings you don't want to see, by id
theme = "dark"             # or "light"
accent = "amber"           # or "teal", "indigo"
open_on = "fixes"          # or "spend", "sessions"
retro_with = "cla"         # or "cdx", "opc": what runs a retro; asks when left out

[prices."my-model"]        # dollars per million tokens, over the price table
input = 2.0
output = 8.0
cache_read = 0.2           # optional
cache_write = 2.5          # optional
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for the development setup, the tests, adding a rule or a
harness, and the commit conventions.

## License

[MIT](LICENSE) © 2026 Tine Kondo

Redaction rules adapt regexes from gitleaks and ripsecrets, the steering-file rules follow
[mattpocock/skills](https://github.com/mattpocock/skills), and prices come from
[models.dev](https://models.dev): see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
