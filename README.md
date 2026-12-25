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

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/images/screenshots/fixes-dark.png">
  <img alt="The fixes screen: three projects, and what to change in one of them, with its impact, tokens and time" src="assets/images/screenshots/fixes-light.png">
</picture>

<sub>Every screenshot shows made-up projects.</sub>

> [!NOTE]
> **Early version.** It reads the sessions of [19 harnesses](#harnesses), but only Claude Code has been
> checked on real sessions, and a [retro](#retro) has only been run with Claude Code. It is not on npm
> or crates.io yet.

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
aioptim findings --harness cla,cdx       # only these harnesses
aioptim findings --since 90d             # look back further (or: --since all)
aioptim findings --min-sessions 3        # ask for more evidence
aioptim findings --json                  # one finding per line, for scripts
aioptim fix <finding>                    # show the change, then write it after a yes
aioptim undo                             # the fixes you applied, and whether they worked
aioptim undo <fix>                       # take one back, after a yes
aioptim retro .                          # have a model judge what the rules can't, after asking
aioptim retro . --with codex             # with this harness: claude, codex or opencode
aioptim report .                         # write a report here: --format html, md or json
aioptim report . --evidence              # with session titles and excerpts
aioptim report --global                  # about your global setup
aioptim sources                          # each harness, and what it lets aioptim find
aioptim prices                           # the date of the model prices
aioptim prices update                    # download newer ones, after asking
```

Without a terminal, `aioptim` prints the findings. `fix`, `undo <fix>`, `retro` and `prices update`
ask first, so they refuse to run without one.

In the terminal UI, `1` to `4` change the view (fixes, spend, sessions, before and after), `enter`
opens a finding, `a` shows what its fix changes and asks before it writes, `u` takes a fix back, `r`
runs a retro, `x` writes a report, and `?` lists every key. The mouse works too. It needs a terminal
of 100×30, and is usable while it reads your sessions for the first time.

### From a finding to a result

A finding shows the sessions behind it, how its saving is worked out, and the fix:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/images/screenshots/finding-dark.png">
  <img alt="A finding: the sessions that show it, how the saving is worked out, and the line to add to CLAUDE.md" src="assets/images/screenshots/finding-light.png">
</picture>

You see the whole change before anything is written. Some fixes are a task to copy to your harness,
or a habit, with nothing to write:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/images/screenshots/apply-dark.png">
  <img alt="The question before a fix is written: its diff, the file, and what the new lines cost in every session" src="assets/images/screenshots/apply-light.png">
</picture>

Once 10 sessions have run since, aioptim compares how often the problem happened before and after. It
shows a trend, not proof of the cause:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/images/screenshots/before-after-dark.png">
  <img alt="Before and after: how often a file was read again, per session, before the fix and since" src="assets/images/screenshots/before-after-light.png">
</picture>

## What it finds

28 rules run on your machine, without a model. A finding needs 2 sessions from the last 30 days, or
one that wasted 5% of the project's tokens or time on its own, unless its rule asks for more. A rule
that can't be sure marks its finding as **possible** and says why.

### Tokens and cost

| Rule              | Fires when                                                                                | Possible  |
| ----------------- | ----------------------------------------------------------------------------------------- | --------- |
| `re-read`         | The same lines of a file are read 3 or more times in a session, with no change in between |           |
| `big-output`      | One tool result is over 10k tokens, and the command does more than show files or diffs    | sometimes |
| `whole-read`      | A file over 1,500 lines is read whole                                                     |           |
| `unused-mcp`      | A configured MCP server is never called in 10 or more sessions that loaded it             | sometimes |
| `unused-skill`    | A skill, command or subagent is never used in 10 or more sessions (Claude Code only)      | sometimes |
| `cache-gap`       | The cached context is written again after a pause                                         |           |
| `cache-break`     | The cached context is written again with no pause, such as after a model change           | sometimes |
| `marathon`        | Over 150k tokens of context are carried into an unrelated task                            | always    |
| `oversized-model` | A costly model does 5 or more short, simple sessions                                      | always    |
| `costly-subagent` | A subagent reads what its parent read too, or takes in 20 times more than it returns      | always    |

### Wandering and slow work

| Rule            | Fires when                                                                                      | Possible |
| --------------- | ----------------------------------------------------------------------------------------------- | -------- |
| `long-search`   | 15 or more searches and reads come before the first edit, which is in the same folder each time |          |
| `retry-loop`    | The same command fails 3 or more times with the same error, with no edit in between             |          |
| `edit-revert`   | A file goes back to an earlier version 2 or more times in a session                             | always   |
| `empty-search`  | 5 or more searches find nothing before the first edit                                           |          |
| `slow-command`  | A command over 60 seconds runs 3 or more times in a session; waiting for a job doesn't count    | always   |
| `serial-calls`  | 4 or more files are read one by one, with nothing between them                                  | always   |
| `approval-wait` | The same harmless command waits 10 or more seconds for permission in 5 or more sessions         |          |

### Agent files and guardrails

| Rule               | Fires when                                                                                   | Possible |
| ------------------ | -------------------------------------------------------------------------------------------- | -------- |
| `sprawl`           | Always-loaded files pass 2,000 tokens, and a section is unused in 90% of 10 or more sessions | always   |
| `duplicate`        | The same lines are in two files that load together                                           |          |
| `cached-lookup`    | Lines repeat what package scripts, config or the folder layout already say                   | always   |
| `stale-line`       | A line names a path, script or command that no longer exists                                 |          |
| `bare-prohibition` | A “don't” has no positive instruction beside it                                              | always   |
| `unread-pointer`   | A doc names the folder where long searches ended, but was not opened                         | always   |
| `no-guardrail`     | Lint, type or test scripts exist, but no hook or CI job runs them                            |          |
| `broken-guardrail` | A hook or CI job calls a script that is missing                                              |          |
| `late-check`       | A lint, format or type check fails right after a commit                                      |          |

### Repeated corrections

| Rule                  | Fires when                                                                  | Possible |
| --------------------- | --------------------------------------------------------------------------- | -------- |
| `repeated-correction` | You correct the agent in similar words in 2 or more sessions (English only) | always   |
| `repeated-context`    | You paste the same block of 10 or more lines in 3 or more sessions          |          |

**Savings are estimates.** Tokens are weighted by price, because a cached token costs far less than
a fresh one. Harnesses don't record the size of each tool result, so it is estimated from its text.
Dollars are API prices, not what a subscription costs you.

The limits were tuned on one machine's Claude Code sessions, where 9 of the 28 rules had hits. The
others are only proven by tests, so read their findings with more care.

## Harnesses

What a harness records decides what aioptim can find:

- **full**: every rule, with savings in tokens and time
- **tokens**: what the recorded fields allow; a missing number shows as `—`, never as a guess
- **behaviour**: wandering, agent files and corrections, with no token savings

| Harness         | Code  | Finds     | Checked          | Limits                                                                                           |
| --------------- | ----- | --------- | ---------------- | ------------------------------------------------------------------------------------------------ |
| Claude Code     | `cla` | full      | on real sessions |                                                                                                  |
| Codex CLI       | `cdx` | full      | not yet          | Not recorded: which add-ons a session loaded                                                     |
| opencode        | `opc` | full      | not yet          | Doesn't mark which tools come from an MCP server                                                 |
| Kilo Code       | `kil` | tokens    | not yet          |                                                                                                  |
| Qwen Code       | `qwn` | tokens    | not yet          |                                                                                                  |
| goose           | `gse` | tokens    | not yet          |                                                                                                  |
| Factory Droid   | `fdr` | tokens    | not yet          | Tokens per session, not per call. Closed source: read from its docs and other tools              |
| Cline           | `cln` | tokens    | not yet          |                                                                                                  |
| Continue        | `cnt` | tokens    | not yet          | Tokens only in sessions of its command line                                                      |
| Cursor          | `cur` | tokens    | not yet          | Tokens only in the editor's older sessions. Closed source: read as other tools read it           |
| Copilot VS Code | `cpv` | tokens    | not yet          | Tokens are too low: only the input of a request's last call is recorded                          |
| Copilot CLI     | `cpc` | tokens    | not yet          | Older versions: tokens per session, and only when it ended normally                              |
| Grok Build      | `grk` | tokens    | not yet          | Read from the source of 1.0.45; later versions are closed source                                 |
| Vibe            | `vib` | tokens    | not yet          | Tokens per session, not per call                                                                 |
| Kiro            | `kir` | behaviour | not yet          | Records credits, not tokens. Closed source: read as other tools read it                          |
| Antigravity     | `agy` | tokens    | not yet          | Older conversations are encrypted, and not read. Closed source: read as other tools read it      |
| Zed             | `zed` | tokens    | not yet          | Tokens per session, and no times                                                                 |
| Devin           | `dvn` | tokens    | not yet          | Not recorded: failures and end times, so no failed or slow commands. Read as other tools read it |
| Aider           | `aid` | tokens    | not yet          | Rounded counts. Found in the current folder and in projects where another harness ran            |

“Checked” says whether the numbers were compared with real sessions. For the others, aioptim follows
the harness's source code or documentation and is tested on made-up sessions, so an error in them is
more likely. If a number looks wrong, please
[open an issue](https://github.com/tinesoft/aioptim/issues), without session text.

## Retro

`aioptim retro <project>` has a model judge what rules can't: instructions that change nothing, review
rules to add, information the agent was missing, and vague first prompts. It also confirms or
dismisses the findings marked possible. It runs once, through a harness you already use, on its
sign-in and at your cost. It first shows what is sent (at most about 40k tokens) and what it may cost.

The harness runs in an empty folder with its tools turned off, as far as it can do that:

| Runs with   | Its tools                                | Good to know                                                                                   |
| ----------- | ---------------------------------------- | ---------------------------------------------------------------------------------------------- |
| Claude Code | All off                                  | Hooks that your organization manages still run                                                 |
| Codex CLI   | Read-only: it can't turn all of them off | Refuses when your `config.toml` sets another provider                                          |
| opencode    | All denied                               | Its plugins and MCP servers may still start, and it records the session. Versions 1 and 2 only |

An answer from Codex CLI or opencode that used a tool is thrown away. Whatever a retro proposes is a
diff that you confirm, and its fixes aren't measured before and after. **A retro has only been
run for real with Claude Code**: for Codex CLI and opencode, the flags come from their documentation,
and the tests use a fake harness.

## Your data

- **Session stores are only read.** A project or your own setup changes only when you say yes to the
  diff that aioptim shows. aioptim never commits to Git.
- **Every fix can be undone.** The files are backed up first, in aioptim's own folder. Undoing keeps
  what you edited since, and says so when it can't.
- **No network**, except when you update the prices or run a retro. Both ask first.
- **A retro sends excerpts of your sessions** to the provider of the harness you run it with: Claude
  Code, Codex CLI or opencode. It shows what and about how much first, and replaces the secrets it
  recognises. The model can't change your files: see [Retro](#retro) for each harness's limits.
- **A report has no session titles or excerpts** unless you add `--evidence`.
- **Numbers only.** aioptim keeps numbers about each session after your harness deletes it, but no
  session text, command or prompt.
- **Secrets are redacted** in everything it shows, when they look like one. Read a report made with
  `--evidence` before you share it.
- **Databases are read from a copy**, so reading one needs as much free disk as its size. Cursor's can
  be tens of GB.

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
[models.dev](https://models.dev). [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) has their licences,
and those of the crates in the binary.
