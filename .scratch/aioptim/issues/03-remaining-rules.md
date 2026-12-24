# 03: The remaining 22 rules

**What to build:** The spec's *Detections* lists 28 rules; 6 are built. Setup rules need MCP config, skills, hooks and CI read (`setup.rs` reads agent files only).

See the [spec](../spec.md).

**Blocked by:** 01

**Status:** ready-for-agent

- [x] Tokens: whole read, unused MCP, unused skill, cache gap, marathon, oversized model, costly subagent
- [x] Wandering: long search, edit and revert, empty search, serial calls, approval wait
- [x] Steering: sprawl, duplicate, cached lookup, bare prohibition, unread pointer, no guardrail, broken guardrail, late check
- [x] Corrections: repeated correction, repeated context
- [x] A global section for findings about the user's own setup

## Comments

Every rule has a firing, a just-under and a silent case (`tests/rules*.rs`). The speed budgets hold, and
the speed test now also has agent files, skills and subagents.

**On real Claude Code sessions** (56 sessions in 4 projects, one machine) 9 of the 28 rules had hits.
Three kinds of finding were plainly wrong, and are fixed:

- subagents that edit, build or test were called costly, because their work isn't in what they return;
- so were subagents whose task is to make a web page short;
- a message from another agent counted as the user coming back from a pause (cache gap).

What is left reads as right or is marked "possible". **Not shown on real sessions:** whole read,
marathon, edit and revert, empty search, serial calls and approval wait never fired. Only 1 of the 4
project folders was still there, and the machine has no MCP servers or skills of its own, so the rules
on the setup are only proven by the tests. Run it on a machine with more setup before 1.0.

**Limits to know:**

- Late check sees CI only when the session itself reads the log with a `gh` command that fails.
- opencode's older stores say when a result was dropped from the context, and re-read then stays silent.
  Whether version 2 records it was not checked, so a re-read there can be a false finding.
- opencode doesn't mark MCP tools. A server counts as used when a tool name starts with its name.
- Codex and opencode don't record which add-ons a session loaded, so an unused MCP server is "possible".
  Unused skill covers Claude Code only.
- Only English corrections are recognised.
