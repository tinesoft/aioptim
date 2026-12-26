# Harness store: Codex CLI (`cdx`)

Research for issue `08-harness-store-codex`. Researched 2026-12-10.

## Sources and method

- **Primary: source code.** `openai/codex` `main` at commit
  [`42c3109a`](https://github.com/openai/codex/tree/42c3109a4ca523391f6e78d705031068bfab1b23)
  (2026-12-10). The latest stable tag at that time was `rust-v0.176.0`. All links below are
  pinned to that commit, and `$SRC` stands for
  `https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs`.
- **Official docs.** These say almost nothing about storage. `docs/config.md`, `docs/exec.md` and
  `docs/getting-started.md` in the repo are now one-line stubs that link to the website. The
  website page [learn.chatgpt.com/docs/codex/cli](https://learn.chatgpt.com/docs/codex/cli) only
  says `codex resume` will "Return to a saved chat", and the `developer-commands` and `wsl` pages
  return 404. **Wherever this note cites no docs, the docs are silent and the claim comes from the
  source code alone.**
- **Starting point.** aikill's
  [agent-path-codex.md](https://github.com/tinesoft/aikill/blob/develop/.scratch/aikill/research/agent-path-codex.md).
  Its paths are re-verified below. One field-name claim in it is corrected (see *Git*).
- **No live store.** Codex is not installed in this sandbox and there is no `~/.codex`, so no real
  file was inspected. The schema below is read from the serde types.

## 1. Store location

**Root (`CODEX_HOME`).** `find_codex_home()`
([`$SRC/utils/home-dir/src/lib.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/utils/home-dir/src/lib.rs))
returns `$CODEX_HOME` when it is set and non-empty. The path must exist and be a directory, and
Codex canonicalizes it. Otherwise the root is `dirs::home_dir()/.codex`. Codex does not use XDG
paths.

| OS | Default root |
|---|---|
| macOS | `~/.codex` (`/Users/<u>/.codex`) |
| Linux | `~/.codex` |
| Windows (native) | `%USERPROFILE%\.codex` (what `dirs::home_dir()` returns) |
| WSL (Codex installed in WSL) | `~/.codex` inside the distro (Linux build) |
| WSL seeing a Windows-side store | `/mnt/c/Users/<u>/.codex` (inferred) |

- **WSL.** The sources say nothing about sharing a store between Windows and WSL. A Windows-native
  Codex writes to `%USERPROFILE%\.codex`, so from inside WSL aigrep would find it under
  `/mnt/<drive>/Users/<u>/.codex`. The `cwd` values in that store are Windows paths
  (`C:\...`). To test whether such a project exists, convert the path to `/mnt/c/...`, the same way
  Codex's own
  [`$SRC/cli/src/wsl_paths.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/cli/src/wsl_paths.rs)
  `win_path_to_wsl` does.
- **Under the root:**
  - Live sessions: `sessions/YYYY/MM/DD/rollout-YYYY-MM-DDThh-mm-ss-<threadId>.jsonl`. The date
    directories and the filename timestamp use **local** time (`OffsetDateTime::now_local()`,
    `precompute_new_rollout_path` in
    [`$SRC/rollout/src/recorder.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/rollout/src/recorder.rs)).
  - Archived sessions: `archived_sessions/`, a **flat** directory (`ThreadListLayout::Flat`, same
    file). The constants are `SESSIONS_SUBDIR` and `ARCHIVED_SESSIONS_SUBDIR` in
    [`$SRC/rollout/src/lib.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/rollout/src/lib.rs).
  - Reverted threads: a thread that has been reverted can own several rollout files, named
    `rollout-<ts>-<threadId>_<rolloutId>.jsonl`
    ([`$SRC/rollout/src/rollout_file_name.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/rollout/src/rollout_file_name.rs)).
  - Compressed files: any rollout may instead be `*.jsonl.zst` (see section 2).
  - Other files:
    - `session_index.jsonl` holds user-assigned thread names
      ([`$SRC/rollout/src/session_index.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/rollout/src/session_index.rs)).
    - `history.jsonl` is a prompt-only log with one `{session_id, ts, text}` per line
      ([`$SRC/message-history/src/lib.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/message-history/src/lib.rs)).
    - SQLite databases (see section 2).
- **SQLite home.** `CODEX_SQLITE_HOME`, or the `sqlite_home` config key, moves only the `*.sqlite`
  files (`SQLITE_HOME_ENV` in
  [`$SRC/state/src/lib.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/state/src/lib.rs)).
- **No project-local session store.** Project `.codex/` holds config, hooks and rules only. This
  agrees with aikill, and the source shows no sessions written under the project.

**Store globs for `AdapterInfo`:**

```
$CODEX_HOME/sessions/**/rollout-*.jsonl
$CODEX_HOME/sessions/**/rollout-*.jsonl.zst
$CODEX_HOME/archived_sessions/rollout-*.jsonl
$CODEX_HOME/archived_sessions/rollout-*.jsonl.zst
```

## 2. Format and schema

**Canonical store: JSONL "rollout" files, one file per thread** (one per rollout, in the reverted
case).

- **Line envelope.** Each line is `{"timestamp": "...Z", "ordinal"?: u64, "type": <kind>,
  "payload": {...}}` (`RolloutLine` and `RolloutItem` in
  [`$SRC/history/src/lib.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/history/src/lib.rs)).
  - The timestamp is UTC with milliseconds (`[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z`,
    in `recorder.rs`).
  - Codex itself parses through `serde_json::Value` first (`decode_rollout_line`). Do the same.
- **`type` values:**
  - `session_meta`, `response_item`, `event_msg` and `turn_context` matter to aigrep.
  - `compacted`, `token_usage_record`, `world_state`, `security_risk_score`, `retained_context`,
    `dynamic_tools_updated`, `inter_agent_communication`, `inter_agent_communication_metadata` and
    `realtime_item` can be ignored.
  - Ignore any unknown `type`, because the enum grows often.
- **First line: `session_meta`.** Its payload is `SessionMetaLine`, which is `SessionMeta`
  flattened plus `git`
  ([`$SRC/protocol/src/protocol.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/protocol/src/protocol.rs)).
  Fields aigrep uses:
  - `id` is the thread id, a UUIDv7 (`Uuid::now_v7()` in `protocol/src/thread_id.rs`).
  - `session_id`, `timestamp` and `cwd`.
  - `originator` and `cli_version`.
  - `source`: `cli`, `vscode`, `exec`, `mcp`, custom, sub-agent or internal.
  - `model_provider` and `history_mode` (see below).
  - `forked_from_id`, `parent_thread_id` and `history_base`.
  - `git`: `{commit_hash, branch, repository_url}`.
  - `base_instructions` is large. Skip it.
- **`response_item` lines** carry the model-level history. The payload is `ResponseItem`
  (`#[serde(tag="type", rename_all="snake_case")]` in
  [`$SRC/protocol/src/models.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/protocol/src/models.rs)).
  Persisted kinds are listed in `should_persist_response_item` in
  [`$SRC/rollout/src/policy.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/rollout/src/policy.rs):
  - `message` (`role`: `user`, `assistant` or `developer`, with `content[]` of
    `input_text`/`output_text`)
  - `reasoning`
  - `function_call` (`name`, `arguments` as a JSON *string*, `call_id`)
  - `function_call_output` (`call_id`, `output` as a string or content items)
  - `custom_tool_call` (`name`, `input` string) and `custom_tool_call_output`
  - `local_shell_call` (`action.command[]`)
  - `web_search_call`, `image_generation_call` and `tool_search_*`
  - `compaction` and `agent_message`
- **`event_msg` lines** carry UI events. Their payload uses `EventMsg`, tagged snake_case. Which
  ones are written depends on **`history_mode`** (`persisted_event_msg` in `policy.rs`):
  - **`legacy`** (the default for older files, and when there is no state DB):
    - `user_message` and `agent_message` (each with `{message}`)
    - `agent_reasoning`
    - `patch_apply_end` (with `changes: {path: {type: add|delete|update, content | unified_diff, move_path}}`)
    - `mcp_tool_call_end` and `web_search_end`
    - `item_completed`, only for a few item kinds
  - **`paginated`** (what new threads use whenever the SQLite state DB is available;
    `thread_processor.rs` around line 1734, and `supports_paginated_history_lists()` returns
    `state_db.is_some()`): the legacy events above are **not** written. Instead each finished item
    is an `item_completed` event whose `item` is a `TurnItem`
    (`#[serde(tag="type")]`, so the variant names are **PascalCase**:
    `UserMessage`, `AgentMessage`, `CommandExecution{command[], cwd, aggregated_output (capped at
    64 KiB), exit_code, duration}`, `FileChange{changes}`, `McpToolCall`, …;
    [`$SRC/protocol/src/items.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/protocol/src/items.rs)).
  - Both modes keep `turn_started`, `turn_complete`, `turn_aborted`, `token_count` and
    `thread_rolled_back`.
  - **`exec_command_end` and `turn_diff` are not persisted in either mode** (they are in the
    "transient" list).
- **`turn_context` lines** hold `{turn_id, cwd, model, ...}`, one per turn. **This is where the model
  comes from.** `session_meta` has only `model_provider`.
- **Compression.** Rollouts older than 7 days can be rewritten as **`.jsonl.zst`** (zstd level 3)
  by a background worker. In this build the worker sits behind the feature flag
  `local_thread_store_compression`, which is `UnderDevelopment` and off by default
  (`compression.rs` constants `MIN_ROLLOUT_AGE`, `COMPRESSED_SUFFIX`; `features/src/lib.rs`). A
  resumed compressed rollout is decompressed back to `.jsonl`. **The adapter must handle both
  forms**, and the `zstd` crate covers it.
- **Migration.** `background_paginated_rollout_migration` (also off by default) rewrites legacy
  rollouts into paginated ones in place, by atomic rename
  ([`$SRC/thread-store/src/local/rollout_migration.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/thread-store/src/local/rollout_migration.rs)).
  A file's `history_mode` can therefore change between scans, so key change detection on
  (mtime, size) as planned.
- **Forks and reverts.** In paginated mode, `history_base` points at the rollout id of another file
  whose prefix this thread inherits. The file of a forked thread may therefore lack the earlier
  messages. For the MVP, index each file on its own, and optionally follow `history_base` via
  `find_rollout_path_by_rollout_id`.
- **Schema version.** There is no explicit version field. Use `session_meta.cli_version` and
  `history_mode` as the markers, and warn (in Sources) on an unknown `history_mode` or when the
  first line is not `session_meta`.

**SQLite (derived, not canonical).** Under `$CODEX_SQLITE_HOME` or `$CODEX_HOME`
([`$SRC/state/src/sqlite.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/state/src/sqlite.rs)):

| File | What aigrep can use it for |
|---|---|
| `state_5.sqlite` | Table `threads(id, rollout_path, created_at, updated_at, source, model_provider, cwd, title, archived, git_sha, git_branch, git_origin_url, history_mode, model, reasoning_effort, first_user_message, name, …)` (`state/migrations/*.sql`, 64 migrations) |
| `thread_history_1.sqlite` | Tables `thread_turns` and `thread_items(item_json)`. A projection of paginated rollouts, rebuilt from them (`thread_history_migrations/0001_thread_history.sql`) |
| `logs_2.sqlite`, `goals_1.sqlite`, `memories_1.sqlite`, `queue_1.sqlite` | Nothing |

- The trailing number is a schema generation, so glob `state_*.sqlite`.
- New databases are in WAL mode, or DELETE mode on NFS.
- **Recommendation:** do not depend on SQLite. The JSONL file is the source of truth and holds
  every field aigrep needs. `state_5.sqlite` is at most an optional fast path for listing threads.
  Reading it would mean opening a live WAL database (see section 5).

## 3. Mapping to `Session` and `Message`

| aigrep field | Codex source |
|---|---|
| `id` | `session_meta.payload.id`, also the UUID in the filename. Use the thread id, not `session_id` (which is the *root* thread's id for sub-agents) |
| `project` | `session_meta.payload.cwd`. A later `turn_context.cwd` can differ, because the user may switch cwd on resume. Use the first value, as Codex's own cwd filter does |
| `project_exists` / orphan | `!Path::new(cwd).exists()`, after Windows-to-WSL conversion when relevant |
| `branch` | `session_meta.payload.git.branch` (optional) |
| `model` | the last (or first) `turn_context.payload.model` |
| `started` | `session_meta.payload.timestamp`, or the first line's `timestamp` |
| `duration` | last line `timestamp` minus first. Paginated `turn_complete` and `thread_turns.duration_ms` give per-turn timing |
| `source_path` | the rollout path |
| title (not in model) | `session_index.jsonl` name, otherwise the first user message |

Choosing the message source:

- **Parse `response_item` for prose and tools in both history modes.** It is written in both, and
  `event_msg` coverage changed between them.
- Use `event_msg` only for extras: `patch_apply_end` in legacy mode, and the
  `CommandExecution`/`FileChange` items in paginated mode.
- Emit each logical message once. Deduplicate by `call_id`/item id, because `response_item` and
  `event_msg` describe the same action twice.

| Role | From |
|---|---|
| user | `response_item` `message` with `role:"user"`. **Drop injected context:** content starting with `<environment_context>`, `<user_instructions>`, `# AGENTS.md instructions for`, `<turn_aborted>`, `<subagent_notification>`. Turn `<user_shell_command>` into a shell message. The legacy `event_msg.user_message.message` is already clean |
| agent | `message` with `role:"assistant"`, the text of `output_text` items. Skip `role:"developer"` and `reasoning` (its content is mostly `encrypted_content`) |
| shell | `function_call` named `shell` (`arguments.command[]`), `shell_command` (`arguments.command` string), `exec_command` (`arguments.cmd`) or `write_stdin`; or `local_shell_call.action.command`. Output comes from the matching `function_call_output.output` by `call_id`. In paginated mode, `item_completed` `CommandExecution` gives `command`, `aggregated_output` and `exit_code` directly |
| diff | `custom_tool_call` (or `function_call`) named `apply_patch`, whose `input` is the `*** Begin Patch` text. `patch_apply_end.changes` (legacy) or `FileChange.changes` (paginated) gives `unified_diff` per path |
| tool | every other `function_call`/`custom_tool_call` (MCP tools, `update_plan`, `web_search_call`, and so on), collapsed |
| code | Codex has no separate code item. Extract fenced blocks from agent text in the parser |
| files_touched | the keys of `changes`, and the paths in `*** Add/Update/Delete File:` lines of the patch |

Tool names are collected from string literals in `core/src/tools` (`exec_command`, `apply_patch`,
`write_stdin`, `shell`, `shell_command`). The set is configurable per model, so default unknown
names to the tool role.

## 4. Resume

**Command: `codex resume <SESSION_ID>`, run from the project directory.** This confirms the
`plan.md` entry, `codex resume {id}`.

- **Arguments** (`ResumeCommand` in
  [`$SRC/cli/src/main.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/cli/src/main.rs)):
  - a positional `SESSION_ID`, which is a UUID *or* a thread name ("UUIDs take precedence if it
    parses")
  - `--last`, `--all` (no cwd filter) and `--include-non-interactive`
  - the normal TUI options, including `-C/--cd`
- **Working directory.** If the current directory differs from the session's recorded cwd, the TUI
  shows a **"Working directory · resume" prompt** (session dir vs current dir;
  `resolve_cwd_for_resume_or_fork` in
  [`$SRC/tui/src/session_resume.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/tui/src/session_resume.rs)).
  Running it from the project directory, as aigrep plans, avoids the prompt. For an orphan,
  run it from anywhere and the user picks in that prompt.
- **Archived sessions.** Resuming one shows an unarchive prompt
  ([`$SRC/tui/src/unarchive_prompt.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/tui/src/unarchive_prompt.rs)),
  so the same command works.
- **Non-interactive equivalent:** `codex exec resume <id> [PROMPT]`
  ([`$SRC/exec/src/cli.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/exec/src/cli.rs)).
  aigrep does not need it.
- **Not verified:** whether an explicit id resumes `source: exec` sessions without
  `--include-non-interactive`. That flag is documented as applying to "the resume picker and
  --last selection" only, which suggests an id works. Test this.

## 5. Read-only safety

- **Live rollout files.** These are append-only JSONL. Per-thread exclusivity uses separate lock
  files in `$CODEX_HOME/thread-writer-locks/`
  ([`$SRC/rollout/src/writer_lock.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/rollout/src/writer_lock.rs)),
  not locks on the rollout itself. Opening a rollout read-only cannot block Codex.
  - Tolerate a partial last line: skip a line that fails to parse at EOF, as Codex's
    `ReverseJsonlScanner` does.
  - Never create files under `CODEX_HOME`. aigrep must not touch `*.lock` files or
    `thread-writer-locks/`.
- **Rename races.** Compression and migration publish by **atomic rename**, holding
  `rollout-maintenance.lock`
  ([`$SRC/rollout/src/maintenance.rs`](https://github.com/openai/codex/blob/42c3109a4ca523391f6e78d705031068bfab1b23/codex-rs/rollout/src/maintenance.rs)).
  So `x.jsonl` can turn into `x.jsonl.zst` between listing a file and opening it. If an open fails
  with NotFound, retry with the other extension. Codex's own reader retries 3 times, 50 ms apart.
  The `notify` watcher will see a remove and a create.
- **SQLite** (only if it is ever used). The files are WAL databases that a live Codex holds open.
  Opening them normally, even read-only, can create the `-shm`/`-wal` files. Use
  `file:...?mode=ro&immutable=1`, accepting that the data may be slightly stale, or copy all three
  files to a temp directory. Codex's own `nfs_migration.rs` notes that "opening WAL databases can
  create shared-memory files". Avoiding SQLite altogether is simpler.

## 6. Support level

**Recommend `full`, which agrees with `plan.md`.**

- The JSONL rollout is local and documented in source through typed serde structs.
- It has every field aigrep needs: id, cwd, branch, model, timestamps, user and agent text, shell
  commands with output, patches with file lists.
- It has a working resume command by id.

Caveats the adapter must handle:

1. The two history modes (`legacy`, `paginated`).
2. `.jsonl.zst` files.
3. `archived_sessions/`.
4. Injected-context user messages.
5. Forked threads whose prefix lives in another file.
6. No explicit schema version, so treat unknown `type` and `history_mode` values as warnings, not
   errors.

The format changes fast (64 state migrations, new `RolloutItem` kinds). Fixture tests must cover
both modes.

## 7. Fixture plan

Commit these to `crates/ai-adapters/tests/fixtures/cdx/` as a fake `CODEX_HOME`:

1. **`sessions/2026/11/29/rollout-2026-11-29T11-05-00-<uuidv7>.jsonl`, legacy mode.** Contents:
   - `session_meta` with `cwd=/tmp/aigrep-fixture/billing-api`, `git.branch=main` and `source=cli`
   - `turn_context` with `model`
   - a user `message`, plus a user message holding `<environment_context>` (must be filtered out)
   - an `event_msg.user_message`
   - `function_call` `shell_command` with its `function_call_output`
   - `custom_tool_call` `apply_patch`, plus `event_msg.patch_apply_end` with an `update` change
   - an assistant `message` with a fenced code block
   - an MCP-style `function_call` for the tool role
   - `token_count`
   - a deliberately truncated last line
2. **A `sessions/.../rollout-...jsonl` in paginated mode.** `history_mode:"paginated"`, with
   `item_completed` `UserMessage`, `AgentMessage`, `CommandExecution` (with `aggregated_output` and
   `exit_code`) and `FileChange`, and `turn_started`/`turn_complete`.
3. **The same as 1, zstd-compressed, under `archived_sessions/`.** The project points at a path that
   does not exist, so this one tests orphans.
4. **Unknown kinds.** One file with an unknown `type` line and `history_mode:"future"`, to test the
   warning path.
5. **`session_index.jsonl`** with one name entry.

How to get them:

- Run `CODEX_HOME=$(mktemp -d) codex` in a throwaway repo with a dummy API key against a local mock,
  or with a real key on a trivial prompt.
- Then scrub the files:
  - replace `base_instructions` with `{"text":"<redacted>"}`
  - remove `encrypted_content` fields
  - rewrite `cwd` and user paths to `/tmp/aigrep-fixture/...`
  - drop `creator_*` and account ids
- Paginated mode needs the state DB enabled, which is the default. Legacy mode is easier to
  hand-write from the serde types above.
- Run aigrep's redaction over the fixtures as a check.
- Write the zstd fixture with `zstd -3`.

## Differences from `plan.md` and the mock

- **Store.** The mock's `~/.codex/sessions` is right but incomplete:
  - add `archived_sessions/`
  - add `*.jsonl.zst`
  - honour `CODEX_HOME`
  - on Windows the root is `%USERPROFILE%\.codex`
- **Resume.** `codex resume {id}` is **confirmed**. It also accepts a thread name. Run it from the
  project directory to skip the cwd prompt.
- **Support.** `full` is **confirmed**.
- **Session ids.** These are UUIDv7. The mock's ids are v4-shaped, which is cosmetic only.
- **Correction to aikill.** The JSONL `session_meta` git fields are `git.commit_hash`, `git.branch`
  and `git.repository_url`. `git_sha`, `git_branch` and `git_origin_url` are the **SQLite**
  `threads` column names.
- **Model.** The model is not in `session_meta`. It is in `turn_context`.

## What aioptim's rules need

Added 2026-12-24 for ticket 02, from the source at `f70b6e7`. Checked on real sessions on
2026-12-26 (see ticket 02): tokens, cache, errors and times all matched.

- **Tokens, newer versions.** A `token_usage_record` line per response: `response_id`, `model`,
  `usage`. It is written when the response ends, before the tool outputs.
- **Tokens, older versions.** `event_msg` `token_count`, after the tool outputs.
  `info.last_token_usage` is the response, `info.total_token_usage` the running total. The line is
  repeated with the same total when only the rate limits change. A file with usage records also has
  these, so only one of the two can be counted.
- **What the numbers mean.** `input_tokens` includes `cached_input_tokens` and
  `cache_write_input_tokens`. `output_tokens` includes the reasoning. A provider can report no
  cache writes; context sent again then shows as fresh input.
- **Exit code and time.** In the output the model saw: lines such as `Process exited with code N`
  (or `Exit code: N`) and `Wall time: N seconds`, up to `Output:`. The oldest versions wrote JSON
  with `metadata.exit_code` and `metadata.duration_seconds`. The wall time leaves out the wait for
  approval, which the record times include.
- **Long commands.** `Process running with session ID N` means the command outlived its call. A later
  `write_stdin` with that `session_id` reports the exit.
- **Paginated history and code mode.** `item_completed` holds `CommandExecution`, `FileChange` and
  `McpToolCall` items. A command run by an `exec` script appears only there.
- **Reads.** There is no read tool. aioptim takes a shell line that does nothing but show one file
  (`cat`, `nl`, `head`, `sed -n`) as a read of those lines, unless its output was cut.
- **Usage limit.** `task_complete` with `error.codex_error_info` = `usage_limit_exceeded`.
- **Moves.** Compressing and archiving rename the file, so its path isn't stable.
