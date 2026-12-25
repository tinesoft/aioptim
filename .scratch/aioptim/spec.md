# AI Optimizer spec

Status: approved on 2026-12-24, from https://claude.ai/artifact/Cv6TvSKop1N1eZoPSCriCM. It changed during the build, so it is no longer a copy of that artifact. The maintainer approved those changes on 2026-12-25.

AI Optimizer (`aioptim`) reads the AI coding sessions stored on a machine and shows, per project, what to change to use fewer tokens, spend less and wander less. Every finding carries the sessions that prove it and a fix that can be copied or applied.

## Promises

- **Session stores are never written.** Databases are read from a snapshot copy, as aigrep does. The copy is a clone where the disk can make one. Elsewhere, a database over 2 GB, or one the disk has no room for, is skipped, and Sources says so.
- **Nothing leaves the machine unless you ask.** Two commands use the network: `aioptim prices update` downloads a price file, and `aioptim retro` runs a harness you already use. Both ask first.
- **No file changes without a confirmed diff.** AI Optimizer never commits to Git.
- **Secrets are redacted** before anything is shown, exported or sent to a retro.
- **Estimates are labelled as estimates.** Where a harness records no tokens, the saving shows as “—”, never as a guess. A finding of the retro that counted no saving shows none.

The first version leaves out an MCP server and a budget check with an exit code.

## Commands and screens

The [interactive terminal mock](https://claude.ai/artifact/Sg5F5A2CVYG5ekEtdxbPEj) decides how the tool looks and reads. This spec decides what it does.

| Command | What it does |
| --- | --- |
| `aioptim` | Opens the terminal UI on ranked fixes. Without a terminal, or with the options of `findings`, prints the findings |
| `aioptim findings [--project <path>] [--harness cla,cdx] [--since 30d] [--min-sessions 2] [--json]` | Prints findings as text or JSON lines. `--min-sessions` says how many sessions must show a problem |
| `aioptim fix <finding>` | Prints the diff, then asks before applying it. It also takes the id of a finding that only one session shows |
| `aioptim undo [<fix>]` | Restores the backup, after asking. Without a fix, lists those applied and whether they worked |
| `aioptim retro <project> [--with codex]` | Runs an LLM retro, after showing its estimated cost |
| `aioptim report <project> [--format html] [--evidence]` | Writes an HTML, Markdown or JSON report in the current folder. `--global` in place of a project reports on the global setup |
| `aioptim sources [--json]` | Lists each harness, its sessions and its tier, as text or JSON |
| `aioptim prices` | Shows the date of the price table, and where it comes from |
| `aioptim prices update` | Downloads a newer price table, after asking |

`fix`, `undo <fix>` and `retro` refuse to run without a terminal, so a script can never confirm on someone’s behalf.

| Screen | Key | Answers |
| --- | --- | --- |
| Fixes | `1` | What should change in this project, most valuable first? |
| Finding | `enter` | What proves it, how is the saving worked out, what is the fix? |
| Spend | `2` | Where do the tokens go, by day, project and harness? |
| Sessions | `3` | Which sessions wasted the most, and when? |
| Before/after | `4` | Did the fixes that were applied work? |
| Sources | `S` | What can each harness tell us? |
| Settings | `s` | Time window, evidence limit, payment type, retro runner |

## How it works

Two Rust crates share the work. `aioptim-core` is a library with no UI and no network code. `aioptim` is the binary with the CLI, the terminal UI, the price download and the retro runner.

1. **Discover.** Each harness adapter lists its store files. Adapters are copied from aigrep.
2. **Read.** The adapter turns each session into ordered calls, with the fields listed below. Only files changed since the last run are read again.
3. **Measure.** Numbers for each session are saved to a local SQLite database.
4. **Read the setup.** Agent files, skills, MCP config, hooks and CI jobs are read for each project and for the user.
5. **Detect.** Each rule reads sessions and setup, and returns findings with evidence.
6. **Rank.** Findings are grouped across sessions, given a saving and sorted by impact.

### What the adapters must add

aigrep’s session model holds text, roles, files and models. It drops everything a cost or time finding needs, so each call gains these fields, all optional:

| Field | Used for |
| --- | --- |
| Input, output, cache read, cache write and reasoning tokens | Cost, cache and context findings |
| Tool name, arguments and target file with line range | Re-reads, long searches, unused tools |
| Output size | Big outputs, when the harness gives no token count |
| Success, error or exit code | Retry loops, late checks |
| Start and end time | Slow commands, waiting, active time |
| Turn number and compaction markers | Marathon sessions, cost of staying in context |

### What is stored

The database keeps numbers, project paths, rule names and a hash that identifies each finding. It keeps no session text, commands or prompts. Evidence is read from the session store when a finding is opened, then redacted.

Numbers outlive the sessions. Claude Code deletes transcripts after 30 days by default, so without this the before/after comparison would lose its “before”. This differs from aigrep, whose index forgets deleted sessions.

Backups of files changed by a fix are stored beside the database, because undo needs them. Settings live in `~/.aioptim/config.toml`, and `AIOPTIM_HOME` moves everything. Its `ignored` setting is a list of ids of findings that are not shown again.

## Detections

There are 28 offline rules in four groups, plus four judgements only the LLM retro makes. A finding needs evidence from at least 2 sessions in the last 30 days. One session is enough when it alone wasted 5% of the project’s tokens or time. The limits below are starting values, to tune on real sessions before 1.0.

### Tokens and cost

| Rule | Fires when | Usual fix |
| --- | --- | --- |
| Re-read | The same file range is read 3+ times in a session, unchanged | Pointer |
| Big output | One tool result is over 10k tokens, and the command does more than show files or diffs (“possible” for MCP tools, and when several commands share the line) | Quieter command |
| Whole read | A file over 1,500 lines is read whole | Rule: search first |
| Unused MCP | A configured server is never called in 10+ sessions that loaded it (“possible” when that isn’t recorded). The saving shows as unknown | Remove from config |
| Unused skill | A skill, agent or command is never used in 10+ sessions | Make it manual only |
| Cache gap | The cached context is written again after an idle pause | Habit |
| Cache break | The cached context is written again with no pause, such as after a model change, but not after a usage limit | Habit |
| Marathon | Over 150k tokens of context are carried into an unrelated task: after a prompt, the edits share no file with the ones before (always “possible”) | Habit |
| Oversized model | A costly model does 5+ short, simple sessions (always “possible”) | Default model setting |
| Costly subagent | A subagent reads 3+ files its parent read too, or only searches and reads and takes in 20 times more tokens than it returns (always “possible”) | Rule |

### Wandering and slow work

| Rule | Fires when | Usual fix |
| --- | --- | --- |
| Long search | 15+ search and read calls come before the first edit, ending in the same folder each time | Pointer, as a brief: aioptim can’t know what the folder is for |
| Retry loop | The same command fails 3+ times with the same error | Check or script |
| Edit and revert | A file goes back to an earlier version 2+ times in a session (always “possible”) | Pointer to the constraint |
| Empty search | 5+ searches in a session find nothing before the first edit | Pointer |
| Slow command | A command over 60 seconds runs 3+ times in a session. It is named after the first part of the line that does real work; waiting for another job does not count | Narrower command, or a quicker Git hook |
| Serial calls | 4+ files are read one by one, with nothing between them (always “possible”) | Rule |
| Approval wait | The same harmless command waits 10+ seconds for permission in 5+ sessions | Permission setting |

### Steering files and guardrails

| Rule | Fires when | Usual fix |
| --- | --- | --- |
| Sprawl | Always-loaded files pass 2,000 tokens and a section that names files or commands is unused in 90% of 10+ sessions (always “possible”) | Move behind a pointer |
| Duplicate | The same lines are in two files loaded together | Single source |
| Cached lookup | Lines restate package scripts, config or the folder layout | Remove |
| Stale line | A named path, script or command no longer exists | Correct or remove |
| Bare prohibition | A “don’t” has no positive instruction beside it (always “possible”) | Add the target behaviour |
| Unread pointer | A referenced doc names the folder where long searches ended, but was not opened (“possible”) | Sharper wording |
| No guardrail | Lint, type or test scripts exist, but no hook or CI job runs them | Hook or CI job |
| Broken guardrail | A hook or CI job calls a missing script | Repair |
| Late check | A lint, format or type check, or a CI log the session reads, fails after a commit with no edit in between | Hook |

### Repeated corrections

| Rule | Fires when | Usual fix |
| --- | --- | --- |
| Repeated correction | Similar corrections appear in 2+ sessions (always “possible”) | Check, else review standard |
| Repeated context | The same block of 10+ lines is pasted in 3+ sessions | Skill or doc |

Findings about the user’s own setup, or seen in several projects, are in a global section.

### Only the retro can judge

- **No-op:** an instruction the model already follows by default
- **Coding standard:** a review rule to add, remove or clarify
- **Missing access:** information the agent needed but could not reach, such as dev server logs
- **Vague start:** first prompts that led to many clarifying turns

The steering and retro checks adapt the `retro` and `writing-for-agents` skills from [mattpocock/skills](https://github.com/mattpocock/skills), which is MIT licensed and will be credited in `THIRD_PARTY_NOTICES.md`.

## Savings and ranking

Tokens are weighted by price, because a cached token costs far less than a fresh one. One weighted token is worth one fresh input token of the model that was used.

```latex
\text{weighted} = \text{input} + \frac{p_{read}}{p_{in}}\,\text{cache read} + \frac{p_{write}}{p_{in}}\,\text{cache write} + \frac{p_{out}}{p_{in}}\,\text{output}
```

- **Content that enters the context** is charged once when written, then again as a cache read on every later turn until the session ends or compacts. This is why one large output early in a session is expensive.
- **The size of a tool result** is not recorded, so it is estimated at 2.4 characters per token, as measured on real Claude Code sessions.
- **Time** is active time: the length of a command or a model turn. Gaps while the user is away do not count.
- **Impact** is the larger of two shares: the finding’s share of the project’s weighted tokens, and its share of active time. 5% or more is high, 2.5% or more is medium, the rest is low.
- **The cost of a fix** is subtracted from its saving. A new line in an always-loaded file costs its tokens in every session, and so does an `AGENTS.md` that the fix makes Claude Code load. A session that only records a sum of its tokens counts with the calls it shows, and the finding then says that the line may cost more.
- **Totals say “up to”.** Two findings can claim the same tokens or the same time, so a total counts each once. It can be smaller than the sum of its findings.
- **Dollars** are labelled “at API prices”. Harnesses marked as a subscription show none.

Prices come from [models.dev](https://models.dev), bundled with each release with their date. A model missing from the table gets tokens but no dollars, and prices can be overridden in the config.

## Fixes

When several fixes would work, the first possible one in this order is proposed:

1. **Remove** something: an unused server, a duplicate, a stale line.
2. **Check:** a hook, lint rule, script or CI job. It costs no tokens and cannot be ignored.
3. **Pointer:** one line that says when to read an existing doc or folder.
4. **Skill or doc:** content loaded only when needed.
5. **Rule:** one line in the file that fits. Judgement calls go in `CODING_STANDARDS.md`, which costs nothing until review.
6. **Habit:** advice to the user, with nothing to write.

### Applying and undoing

1. Show the full diff, the target path and the always-loaded cost.
2. After confirmation, check that the file has not changed since the diff was made. If it has, show a new diff.
3. Save a backup, then replace the file in one step, so a crash cannot leave half a file.
4. Record the fix for the before/after comparison.

Undo restores the backup. If the file was edited since, undo takes back only the fix and keeps those edits. When they touch the same lines, the backup wins, and the reverse diff says what is lost. Both are shown before asking. Fixes to global files are marked, because they affect every project.

Rules only write a hook, lint or CI change for setups they recognise, such as husky, pre-commit, Make, npm scripts and GitHub Actions. A hook comes before a CI job, and a check goes in a CI job only when that job already runs the same tool. For any other setup, the fix is a brief to copy to a harness. So is it for a project with npm scripts or Make, but no hook or CI job yet.

### How agent files are written

- State the behaviour wanted. A prohibition appears only as a hard limit, with the target behaviour beside it.
- Point to content. Do not copy what the agent can look up in the repo.
- Say what a pointer leads to and when to follow it.
- Keep each meaning in one place.
- Use one short instruction per line, under the heading where it belongs.

Rules may add, remove or move lines. Only the retro may propose rewording or restructuring. New lines go in the file the repo already uses. When there are several, `AGENTS.md` becomes the single source and the others point to it. When loading it would cost more than the fix saves, the line goes in the file the harness already loads.

## LLM retro

A retro takes the findings the rules already made and judges what rules cannot. It runs only when asked, on one project, through Claude Code, Codex CLI or opencode.

1. **Prepare.** Collect the project’s findings, short excerpts of their evidence and its agent files. Redact them, and cap the total at 40k tokens.
2. **Confirm.** Show the runner, what is sent and the estimated cost. The excerpts go to that harness’s provider.
3. **Run.** Start the harness in its non-interactive mode, in an empty temporary folder, with tools off. Codex CLI cannot turn all of them off, so it runs read-only and the dialog says so. An answer that comes with a tool call is thrown away.
4. **Check the answer.** It must match a fixed JSON format, and every finding must cite evidence that was sent, in its own words. Anything else is dropped.
5. **Add.** New findings are marked “from the retro”. Findings marked “possible” are confirmed or dismissed. Rewrites arrive as diffs to confirm.

Session text can contain instructions, so it is sent as quoted data. What a hostile transcript could still do differs by harness:

- **Claude Code** runs with every tool off, so the model can only answer.
- **Codex CLI** keeps a tool or two that cannot be turned off. It runs in a read-only sandbox, so the model may call them, but they cannot change a file.
- **opencode** runs with an agent that is denied every tool. It may still start the user’s own plugins and MCP servers, which run as they do in any session.

Whatever the answer says, it only becomes findings, and each change stays behind a diff to confirm.

A harness may record a retro as a session of its own. AI Optimizer recognises its temporary folder and leaves them out of every count.

The last retro of each project is kept, and the next one replaces it.

## Before and after

Each applied fix is measured by its own rule: how often the problem happens per session, in the 30 days before and in all sessions since.

| Result | When |
| --- | --- |
| Too early | Fewer than 10 sessions since the fix |
| Lower | The rate fell by 20% or more |
| No change | The rate moved by less than 20% |
| Higher | The rate rose by 20% or more |
| Not measured | No session from the 30 days before shows the problem, or a retro proposed the fix, so no rule counts it |

A problem of the setup counts as once per session until its rule no longer finds it.

This shows a trend, not proof of cause, and the screen says so. When a written rule shows no change, the next stronger fix is proposed: a check in place of a rule. It is a brief to copy, because aioptim does not write such a hook or script itself.

Habits can be marked as done, and are measured the same way.

## Harness tiers

The tier says which findings a harness can support. It comes from the fields noted in aigrep’s store research. Each one still has to be confirmed on a real session before its adapter ships.

| Tier | Harnesses | Findings |
| --- | --- | --- |
| Full | Claude Code, Codex CLI, opencode | All, with token and time savings |
| Tokens | Kilo Code, Qwen Code, goose, Factory Droid, Cline, Continue, Cursor, Copilot VS Code, Copilot CLI, Grok Build, Vibe, Antigravity, Zed, Devin, Aider | All that the recorded fields allow, with gaps shown |
| Behaviour | Kiro | Wandering, steering and corrections, without token savings |

- **Partial token data:** Continue records tokens in its CLI only, Cursor in the editor sessions of older versions only, Copilot VS Code per request with the input of its last call only, and Factory Droid, Vibe, Zed and older versions of Copilot CLI per session rather than per call. Grok Build records them per turn, with its subagents' in the same sum.
- **Kiro** has usage records, but they hold credits, not tokens, so it stays in the behaviour tier.
- **Devin** is closed source, and only the place of its store is documented. How it is read comes from other open-source tools, and it records no failed commands.
- **Aider** keeps chat text, with a rounded count of the tokens of each message. It records no reads and no results of commands, so it gets the fewest findings. Its file is inside each project: aioptim looks in the current folder and in the projects that other sessions were in, and never searches the home folder.
- A harness that changes its format drops to a warning in Sources, and never breaks a scan.

## Repository, tests and build order

The repo is `tinesoft/aioptim`, MIT licensed, with the same tooling as aigrep:

- Nx 24 with `@monodon/rust`, pnpm and Rust 1.94 as the minimum
- husky, commitlint, lint-staged, prettier and the linear history rule
- The same devcontainer, with its volume and names changed
- The same `ci.yml` and `release.yml`, publishing to crates.io, npm (`@aioptim/cli`) and GitHub releases with an MSI
- `CLAUDE.md`, `GLOSSARY.md`, `docs/adr/` and `docs/design/`, in aigrep’s style

aigrep’s semantic search and its model libraries are not copied, nor is the vendored `gemm-common` patch.

### Tests

- **Fixtures** per harness, made by script, with token, error and timing fields. No real session is committed.
- **Every rule** has a case that fires, a case just under its limit and a case that must stay silent.
- **Guards** run in CI: session stores stay unchanged, no network without a request, no secret in any output.
- **Apply and undo** are tested for changed files, missing files, line endings and file permissions.
- **Screens** are checked with ratatui snapshots, in both themes.
- **Speed:** a first scan of 5,000 sessions in under 30 seconds, and a later start in under 300 ms, and the findings of 40 projects in under a second.

### Build order

1. Repo, tooling, CI and an empty binary
2. Session model, Claude Code adapter, local database, `sources` and prices
3. The first six rules, one from each kind of evidence, with `findings`
4. Codex and opencode adapters
5. The remaining rules
6. Terminal UI
7. Apply, undo and before/after
8. LLM retro and reports
9. The other 16 adapters
10. Docs, packaging and a release dry run

Steps 1 to 3 give a usable command line tool. That is the point to run it on your own sessions and tune the limits, before the rest is built on them.

## Risks and open questions

- **False findings cost trust.** The limits are guesses until they run on real sessions, so tuning comes at step 3 and not at the end.
- **Store formats are private and change.** Three harnesses get deep support, so most of the upkeep stays there.
- **Unused MCP servers may cost little.** Some harnesses load tool definitions only when needed. The saving must come from recorded token counts, or show as unknown.
- **codeburn already finds several of the same token problems.** AI Optimizer stands apart through per-project fixes, checks before rules, wandering and before/after.

Still to do:

- [x] Run steps 1 to 3 on a real machine, and note which findings are wrong: see [ticket 01](issues/01-tune-the-first-rules.md)
