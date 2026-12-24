# Research: Devin CLI (`dvn`) store, format and token records

Ticket: [24](../issues/24-devin.md). Written for aioptim, unlike the notes copied from aigrep.

## Sources and method

Devin is closed source, and no Devin store was available. So there are two kinds of evidence, and each
claim below says which it rests on:

- **Official:** the Devin docs, read on 2026-12-24.
  - [On-disk formats](https://docs.devin.ai/federal/air-gapped/on-disk-formats.md) of the air-gapped build
  - [Changelog](https://docs.devin.ai/cli/changelog/stable.md)
  - [Hooks](https://docs.devin.ai/cli/extensibility/hooks/lifecycle-hooks.md)
  - [Subagents](https://docs.devin.ai/cli/subagents.md)
- **Second-hand:** three open-source tools that read the store. Nobody at Devin confirms their schema.
  - codeburn at `1abd53d`:
    [notes](https://github.com/getagentseal/codeburn/blob/1abd53d7b9d3fcc10c0b6b6f53eb9f633d3c2c20/docs/providers/devin.md),
    [parser](https://github.com/getagentseal/codeburn/blob/1abd53d7b9d3fcc10c0b6b6f53eb9f633d3c2c20/src/providers/devin.ts)
  - agentsview at `5503b1a`:
    [parser](https://github.com/kenn-io/agentsview/blob/5503b1a238abbd943782dfc9e9ec7589ccd694e5/internal/parser/devin.go)
  - agent-sessions at `818d2dd`:
    [reader](https://github.com/jazzyalex/agent-sessions/blob/818d2ddce5a27a64cf00dfb3a963408a46dff3ef/AgentSessions/Devin/DevinSqliteReader.swift),
    [made-up session](https://github.com/jazzyalex/agent-sessions/blob/818d2ddce5a27a64cf00dfb3a963408a46dff3ef/Resources/Fixtures/stage0/agents/devin/small.json),
    whose shape its author says they checked against version 3000.3.27

## TL;DR

| Topic | Finding | Evidence |
|---|---|---|
| Store | One SQLite database with every session, `sessions.db` | Official |
| Schema | `sessions`, and `message_nodes` with one JSON message per row | Second-hand |
| Tokens | Per request: fresh input, output, cache read and cache write | Second-hand |
| Errors | Neither a failure flag nor an exit code is known | Not found |
| Tier | **Tokens** | Follows from the above |

## 1. Where it is (official)

| System | Path |
|---|---|
| macOS and Linux | `~/.local/share/devin/cli/sessions.db`; `XDG_DATA_HOME` is honoured on both |
| Windows | `%APPDATA%\devin\cli\sessions.db` |

- The air-gapped build has `cli-federal` in place of `cli`. The docs give full paths only for that build, and say
  that the standard one uses `cli`.
- `DEVIN_SESSIONS_DIR` moves the database to another folder (changelog). That the file keeps its name there is
  a guess.
- `sso_tokens.toml` and other secrets are close by. aioptim opens `sessions.db` only.
- The air-gapped build also writes an audit log. It doesn't exist in other builds, so it is not read.

Sessions of Devin in the cloud are not in this store.

## 2. Schema (second-hand)

```sql
CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT NOT NULL, backend_type TEXT,
  model TEXT NOT NULL, agent_mode TEXT, created_at INTEGER NOT NULL, last_activity_at INTEGER NOT NULL,
  title TEXT, main_chain_id INTEGER, hidden INTEGER NOT NULL DEFAULT 0, metadata TEXT);
CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL,
  node_id INTEGER NOT NULL, parent_node_id INTEGER, chat_message TEXT NOT NULL,
  created_at INTEGER NOT NULL, metadata TEXT, UNIQUE(session_id, node_id));
```

- **Times** are whole seconds. The tools also accept milliseconds.
- **Hidden** sessions (`hidden = 1`) are skipped by the tools that read this column.
- **The messages form a tree.** `main_chain_id` is the end of the current conversation: follow
  `parent_node_id` from there to the start. agent-sessions found 87% of the rows of one large store off that
  chain, and a database of 5.4 GB.
- **Off the chain** are retries, steps the user went back from, and other requests. They were paid for.
- `prompt_history` and `tool_call_state` exist too. No tool describes what the second one holds.
- `transcripts/*.json` are written when a session is exported. They copy the database, so they are not read.

## 3. A message (second-hand)

```jsonc
{
  "role": "assistant",            // or system, user, tool
  "content": "…",                 // or [{"type": "text", "text": "…"}]
  "tool_calls": [{ "id": "call_1", "index": 0, "kind": "function", "name": "read", "arguments": {} }],
  "tool_call_id": "call_1",       // in a tool message
  "metadata": {
    "is_user_input": true,        // in a user message, only when the user wrote it
    "request_id": "…",
    "generation_model": "gpt-5-3-codex",
    "created_at": "…",            // when the request was made
    "metrics": { "input_tokens": 0, "output_tokens": 0, "cache_read_tokens": 0, "cache_creation_tokens": null }
  }
}
```

- **Tokens:** `input_tokens` leaves out the cached tokens. The official audit log is different: its
  `input_tokens` has them.
- **Retries** are sibling messages with the same `request_id` and the same numbers, so a request counts once.
- **Models:** `gpt-5-3-codex` is `gpt-5.3-codex`, and an effort such as `-high` can follow. A name such as
  `MODEL_…` is a placeholder: use the session's model.
- **Compaction:** a request with the model `compactor` writes the summary.

## 4. Tools

The names are official, from the hooks page: `read`, `write`, `edit`, `apply_patch`, `notebook_read`,
`notebook_edit`, `grep`, `glob`, `exec`, `get_output`, `write_to_process`, `kill_shell`, `webfetch`, `skill`,
`run_subagent`, `read_subagent`, `mcp__<server>__<tool>` and others. The docs say these are the names that
hooks get. agent-sessions' made-up session has `read_file`, so the stored names could differ.

Of the arguments, only `command` of `exec` is official. `path` is in agent-sessions' made-up session. The
others that the adapter knows (`file_path`, `offset`, `limit`, `old_string`, `new_string`, `patch`) are what other
harnesses use, and **no source shows them for Devin**.

A hook gets `success` and `error` with each result. Where the database keeps them, if it does, is not known.

## To check on a real store

1. The names of the tools and of their arguments
2. How a failed command looks, and what `tool_call_state` holds
3. Whether a forked session copies its messages, with the same `request_id`
4. Where the messages of a subagent are
5. Whether `cache_creation_tokens` is outside `input_tokens`
