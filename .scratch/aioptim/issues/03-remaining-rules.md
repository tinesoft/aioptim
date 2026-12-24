# 03: The remaining 22 rules

**What to build:** The spec's *Detections* lists 28 rules; 6 are built. Setup rules need MCP config, skills, hooks and CI read (`setup.rs` reads agent files only).

See the [spec](../spec.md).

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Tokens: whole read, unused MCP, unused skill, cache gap, marathon, oversized model, costly subagent
- [ ] Wandering: long search, edit and revert, empty search, serial calls, approval wait
- [ ] Steering: sprawl, duplicate, cached lookup, bare prohibition, unread pointer, no guardrail, broken guardrail, late check
- [ ] Corrections: repeated correction, repeated context
- [ ] A global section for findings about the user's own setup
