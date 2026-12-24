# aioptim

aioptim (AI Optimizer) reads the AI coding sessions stored on the machine and shows, per project,
what to change to use fewer tokens, spend less and wander less.

## Language

### Sources

**Harness**:
An AI coding tool that records sessions on disk (Claude Code, Codex CLI, Cursor, …), identified by a
fixed 3-letter code (`cla`, `cdx`, `cur`, …), the same as in aigrep.
_Avoid_: Agent, tool, provider, assistant

**Store**:
The place on disk where a harness keeps its sessions (a folder of transcript files, or a database).
aioptim never writes to one.
_Avoid_: Data dir, history folder

**Adapter**:
The part of aioptim that knows how to find and read one harness's store.
_Avoid_: Scanner, plugin, parser

**Tier**:
How much a harness's sessions let aioptim find: full (tokens, errors and times), tokens (with gaps)
or behaviour (no tokens).
_Avoid_: Support level, status

### Sessions

**Session**:
One conversation with a harness, usually tied to a project.
_Avoid_: Chat, conversation, thread, task

**Subagent session**:
A session a harness starts from inside another one (its parent). It counts with its parent.
_Avoid_: Sidechain, child task

**Role**:
Who acts in a session: the user, or the agent, which is the model at work with its tools. "Agent"
means only that, never the harness.
_Avoid_: Actor, speaker

**Project**:
The folder a session was run in. A worktree that Claude Code made belongs to its repo.
_Avoid_: Workspace, repo, cwd

**Call**:
One request to the model, with the tokens it was billed.
_Avoid_: Turn, message, request

**Tool call**:
One tool the model ran, with its result: a read, a search, an edit, a command.
_Avoid_: Action, step

**Context**:
Everything sent to the model in one call.

**Compaction**:
The harness replacing the context with a summary.

### Findings

**Rule**:
A check that runs offline and says what was wasted, on what and how often (re-read, retry loop, …).
A line a project gives its agents is an instruction, not a rule.
_Avoid_: Detector, heuristic, detection

**Fact**:
Something a session loaded, used, touched or ran, kept as a hash. It lets a rule find what no session
does.
_Avoid_: Event, usage

**Hit**:
One rule firing on one subject in one session.
_Avoid_: Match, occurrence

**Subject**:
What a hit is about, the same in every session: a file, a command, a cause.

**Finding**:
The same rule firing on the same subject in enough sessions of a project, with its saving, its
evidence and a fix.
_Avoid_: Issue, problem, warning

**Possible**:
A finding whose rule can't be sure, and says why.

**Evidence**:
The sessions that show a finding.
_Avoid_: Proof, example

**Weighted tokens**:
Tokens counted by price: one is worth one fresh input token of the model that was used.
_Avoid_: Tokens (alone, for a cost), credits

**Saving**:
What a fix would have avoided in the window: weighted tokens, time, dollars at API prices. Always an
estimate, and always "up to".
_Avoid_: Gain, waste (which is what a hit measures)

**Active time**:
The time the model and its tools worked, without the wait for the user's next message.
_Avoid_: Duration

**Impact**:
The larger of a finding's share of the project's weighted tokens and of its active time: high,
medium or low.
_Avoid_: Severity, priority

### Fixes

**Fix**:
What to change: a check, a setting (a "config" fix), a pointer, a skill, an instruction (a "rule" fix)
or a habit.
_Avoid_: Suggestion, recommendation

**Check**:
A hook, script, lint rule or CI job. It costs no tokens and can't be ignored, so it comes first.

**Pointer**:
A line in an agent file that says when to read something, instead of repeating it.

**Edit**:
One change to one file that a fix makes, as data that can be applied.
_Avoid_: Patch, diff (which is how it is shown)

**Brief**:
A fix written as a task to copy to a harness, when aioptim can't make the edits itself.
_Avoid_: Prompt, instructions

**Habit**:
Advice to the user, with no file to change. It can be marked as done.

**Applied fix**:
A fix that was written, or a habit marked as done. It keeps a backup, for undo, and is measured until
it is undone.

**Result**:
Whether an applied fix worked: its rule's rate per session in the 30 days before, against the rate
since. Too early, lower, no change or higher; not measured for a fix from a retro, or when nothing
before the fix shows the problem.
_Avoid_: Proof, success

**Open finding**:
A finding with something left to do: no fix is applied, or the last one didn't help, and no retro
dismissed it.

**Agent file**:
A file a harness loads into every session: `AGENTS.md`, `CLAUDE.md`.
_Avoid_: Steering file, memory file, rules file

**Add-on**:
Something the user adds to a harness that the model can use: an MCP server, a skill or command, or a
subagent definition.
_Avoid_: Plugin, extension, tool

**Global setup**:
The user's own agent files, add-ons and settings, which every project loads. Findings about it have a
section of their own.
_Avoid_: User config, home setup

**Always loaded**:
Text that costs tokens in every session, whether or not it is useful there.

**Retro**:
A judgement of one project's findings by a model, run on request through an installed harness.
_Avoid_: Review, analysis

**Verdict**:
What a retro says about a possible finding: confirmed or dismissed.

**Runner**:
The harness that runs a retro.

**Redaction**:
Replacing detected secrets with `xxx…████████` everywhere aioptim shows or writes text.
_Avoid_: Masking, scrubbing
