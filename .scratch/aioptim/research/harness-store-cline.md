# Research: Cline (`cln`) session store, format and resume

Ticket: `.scratch/aigrep/issues/21-harness-store-cline.md`

## Method and sources

No Cline store exists on the research machine (`~/.cline`, every editor's
`globalStorage/saoudrizwan.*`, `~/.vscode-server/.../saoudrizwan.*` and `/mnt/c/Users` are all absent),
so nothing below is **[verified]** against a live install. Every claim is **[source]** (read from the
code) or **[docs]** (read from the docs that ship in the repo and publish to docs.cline.bot).

Primary sources: two shallow clones of `github.com/cline/cline` (a monorepo since 2026):

| Ref | Commit | What it is |
|---|---|---|
| `main` | `271201e0432e841a32e04ed4b00ee95d75cf7624` (2026-12-09) | Extension 4.1.28 "next" (SDK-based) bundle, CLI `@cline/cli` 3.0.76, SDK `sdk/packages/*`, docs `docs/` |
| `legacy-extension` | `7761370240ffce9e3890cb56f6c51655f3f5b0a7` (2026-08-18) | Extension 4.0.12, the pre-SDK "legacy" bundle that still ships inside the 4.1.x VSIX |

In the citations below, `main:` and `legacy:` are paths in those trees (`https://github.com/cline/cline/blob/<sha>/<path>`).
The starting point, aikill's `agent-path-cline.md` (develop, researched 2026-08-11), was re-checked
against these. Where this note disagrees with it, the note says so.

## Headline: Cline now has three stores, not one

The marketplace extension `saoudrizwan.claude-dev` 4.1.x is a loader with **two full extension
bundles** in one VSIX. Per window it activates either the **legacy** bundle or the SDK-based
**next** bundle (PostHog percentage flag `ext-sdk-bundle-rollout`, user setting
`cline.rollout.bundleOverride: auto|next|legacy`, env `CLINE_BUNDLE_OVERRIDE`)
[source: `main:apps/vscode-rollout/README.md`]. In the README's words, "tasks created on the SDK bundle are stored as SDK sessions the legacy bundle doesn't
list". The standalone CLI writes to the same SDK store. So one machine can hold:

| # | Store | Written by | Shape |
|---|---|---|---|
| A | `<editor globalStorage>/saoudrizwan.claude-dev/tasks/<taskId>/` + `state/taskHistory.json` | legacy bundle running in a VS Code-family editor (every user before the SDK rollout) | one dir of JSON files per task |
| B | `~/.cline/data/tasks/<taskId>/` + `~/.cline/data/state/taskHistory.json` | legacy bundle running in the standalone host (JetBrains plugin, and the pre-SDK CLI) | same as A |
| C | `~/.cline/data/sessions/<sessionId>/` + `~/.cline/data/db/sessions.db` | next (SDK) bundle in any editor, JetBrains on next, and the CLI 3.x | JSON manifest + JSON messages per session, plus a SQLite index |

The next bundle reads A and B **read-only** (as "legacy tasks") and merges them into its History view.
It never migrates them into C [source: `main:apps/vscode/src/sdk/sdk-task-history.ts` `getLegacyDataDirs()`
returns `[~/.cline/data, context.globalStorageUri.fsPath]`, `main:apps/vscode/src/sdk/legacy-state-reader.ts`].
aigrep must therefore scan all three and dedupe by id (A and B can both list an id; next dedupes by
first-seen).

## Store locations

### A: legacy, VS Code-family editors

`globalStorageFsPath` is VS Code's `context.globalStorageUri.fsPath`
[source: `legacy:apps/vscode/src/extension.ts` ~l.645]. VS Code itself defines the location,
`<user-data-dir>/User/globalStorage/<publisher>.<name>/`. Extension id: `saoudrizwan.claude-dev`.
The nightly build is a separate id, `saoudrizwan.cline-nightly` [source: `main:apps/vscode-rollout/README.md`
"Nightly channel"].

| Editor | macOS | Linux | Windows |
|---|---|---|---|
| VS Code | `~/Library/Application Support/Code/User/globalStorage/saoudrizwan.claude-dev/` | `~/.config/Code/User/globalStorage/saoudrizwan.claude-dev/` | `%APPDATA%\Code\User\globalStorage\saoudrizwan.claude-dev\` |
| VS Code Insiders | `…/Code - Insiders/User/globalStorage/…` | `~/.config/Code - Insiders/…` | `%APPDATA%\Code - Insiders\…` |
| Cursor | `…/Cursor/User/globalStorage/…` | `~/.config/Cursor/…` | `%APPDATA%\Cursor\…` |
| Windsurf | `…/Windsurf/User/globalStorage/…` | `~/.config/Windsurf/…` | `%APPDATA%\Windsurf\…` |
| VSCodium | `…/VSCodium/User/globalStorage/…` | `~/.config/VSCodium/…` | `%APPDATA%\VSCodium\…` |
| Antigravity | `…/Antigravity/User/globalStorage/…` | `~/.config/Antigravity/…` | `%APPDATA%\Antigravity\…` |

- The editor list comes from the docs [docs: `main:docs/getting-started/installing-cline.mdx`: "VS Code, Cursor, JetBrains, Windsurf, VSCodium, Antigravity"].
  The per-editor app-data folder names follow each fork's own convention. Cline's sources are silent on them,
  so treat the non-VS Code rows as **[inferred]**. The Cursor/Windsurf adapters' research should confirm the folder names.
- **Portable mode / `--user-data-dir`** moves the root. The Cline sources do not mention it.
- **Remote (SSH / WSL / Dev Containers):** `package.json` declares no `extensionKind` [source: `main:apps/vscode/package.json`],
  so it gets VS Code's default for an extension with a `main`: a workspace extension. It runs on the remote, and its
  store is `~/.vscode-server/data/User/globalStorage/saoudrizwan.claude-dev/` on the remote host (`~/.cursor-server/…`,
  `~/.windsurf-server/…` for the forks; **[inferred]** from VS Code's remote architecture, Cline sources are silent).
- **WSL:** a Windows-side store seen from WSL is `/mnt/c/Users/<user>/AppData/Roaming/<Editor>/User/globalStorage/saoudrizwan.claude-dev/`.
  A window connected *to* WSL writes the store inside WSL, under `~/.vscode-server/…`.
- Layout inside the root [source: `legacy:apps/vscode/src/core/storage/disk.ts` `GlobalFileNames`,
  `ensureTaskDirectoryExists`, `getTaskHistoryStateFilePath` (`state/taskHistory.json`)]:
  `tasks/<taskId>/{api_conversation_history.json, ui_messages.json, context_history.json, task_metadata.json, settings.json}`,
  `state/taskHistory.json`, `checkpoints/<cwdHash>/` (shadow git), `settings/cline_mcp_settings.json`, `cache/`.

**Correction to aikill:** the task index is **not** read from VS Code's `state.vscdb`. Since
`migrateTaskHistoryToFile` it is a plain file, `<root>/state/taskHistory.json`. Only very old installs still
hold a `taskHistory` key in the editor's `state.vscdb`, and the migration moves it out on first run
[source: `legacy:apps/vscode/src/core/storage/state-migrations.ts` l.70ff]. aigrep does not need to open `state.vscdb`.

### B: legacy, standalone host (JetBrains, pre-SDK CLI)

The standalone host sets `globalStorageUri = $CLINE_DIR/data`, or `~/.cline/data` when unset
[source: `legacy:apps/vscode/src/standalone/vscode-context.ts` l.18-53]. That makes the task dir `~/.cline/data/tasks/<taskId>/`
and the index `~/.cline/data/state/taskHistory.json`. The next bundle reads this same location as its
default legacy dir [source: `main:apps/vscode/src/sdk/legacy-state-reader.ts` `resolveDataDir`: "CLINE_DATA_DIR env > CLINE_DIR env + /data > ~/.cline/data"].
On Windows that is `%USERPROFILE%\.cline\data\…`, which WSL sees as `/mnt/c/Users/<user>/.cline/data/…`.

The legacy source states that VS Code tasks are **not** shared with this location
(`legacy:apps/vscode/src/hosts/vscode/vscode-to-file-migration.ts` header: "task history is NOT yet shared
across clients … TODO: Migrate … tasks/"). Only settings and secrets moved to `~/.cline/data`.

### C: SDK sessions (next bundle, CLI 3.x, SDK)

[source: `main:sdk/packages/shared/src/storage/paths.ts`; docs: `main:docs/getting-started/config.mdx`]

| Item | Default | Override (first match wins) |
|---|---|---|
| Cline dir | `~/.cline` | `CLINE_DIR`, CLI `--config <path>` |
| Data dir | `~/.cline/data` | `CLINE_DATA_DIR`, CLI `--data-dir <path>` (also turns on sandbox mode) |
| Session artifacts | `~/.cline/data/sessions/` | `CLINE_SESSION_DATA_DIR` |
| SQLite index | `~/.cline/data/db/sessions.db` | `CLINE_DB_DATA_DIR` |
| Sandbox sessions | (off) | `CLINE_SANDBOX=1`, `CLINE_SANDBOX_DATA_DIR` |

`os.homedir()` makes the path the same on all three OSes: `C:\Users\<u>\.cline` on Windows. The VS Code next bundle
uses the local backend [source: `main:apps/vscode/src/sdk/vscode-session-host.ts` `backendMode: "local"`],
so editor sessions and CLI sessions share one store. Sessions also carry a `source` field:
`vscode | cli | jetbrains | kanban | …` [source: `main:sdk/packages/core/src/types/common.ts` `SessionSource`].

Per session [source: `main:sdk/packages/core/src/services/session-artifacts.ts`]:
`sessions/<id>/<id>.json` (manifest), `sessions/<id>/<id>.messages.json`, and optionally
`sessions/<id>/<id>.compaction.json`. Subagent and team children use ids of the form `<root>__<agentId>`
and are stored under the root's dir [source: `main:sdk/packages/core/src/session/models/session-graph.ts`].

### Project-local stores

None for transcripts. Every task and session is keyed globally. `<repo>/.clinerules/` and `<repo>/.cline/` hold
config only (aikill finding, confirmed by `GlobalFileNames` and `docs/getting-started/config.mdx`).

## Format and schema

### Legacy task (stores A and B)

All files are plain JSON with no schema-version field. The reader filters three retired `say` types
(`error_retry`, `api_req_retried`, `task_progress`) [source: `main:apps/vscode/src/sdk/legacy-state-reader.ts`].

- `state/taskHistory.json`: a `HistoryItem[]` with fields `id, ulid?, ts (epoch ms), task (first prompt), tokensIn, tokensOut,
  cacheWrites?, cacheReads?, totalCost, size?, shadowGitConfigWorkTree?, cwdOnTaskInitialization?,
  conversationHistoryDeletedRange?, isFavorited?, checkpointManagerErrorMessage?, modelId?`
  [source: `legacy:apps/vscode/src/shared/HistoryItem.ts`]. The task id is an epoch-ms string.
- `tasks/<id>/api_conversation_history.json`: an `Anthropic.MessageParam[]` (`role: user|assistant`, `content`: string, or
  blocks `text | tool_use | tool_result | thinking | image`), possibly with extra Cline fields per message.
  Depending on the model, tool calls are native `tool_use` blocks or XML tool tags inside assistant text
  (`execute_command`, `write_to_file`, `replace_in_file`, `read_file`, …) [source: `legacy:apps/vscode/src/shared/tools.ts`;
  `main:apps/vscode/src/sdk/legacy-task-handling.ts` converts both block forms]. User turns carry an
  `<environment_details>` block that includes `# Workspace Configuration` JSON with `latestGitBranchName`
  [source: `legacy:apps/vscode/src/core/task/index.ts` ~l.4485].
- `tasks/<id>/ui_messages.json`: a `ClineMessage[]`, the rendered transcript: `{ts, type: "ask"|"say", ask?, say?, text?, reasoning?,
  images?, files?, partial?, commandCompleted?, lastCheckpointHash?, conversationHistoryIndex?, modelInfo?}`
  [source: `legacy:apps/vscode/src/shared/ExtensionMessage.ts` l.123ff]. The `say` values include `task, text, reasoning,
  user_feedback, user_feedback_diff, command, command_output, tool, completion_result, api_req_started, error, …`.
  `say:"tool"` text is a JSON `ClineSayTool` `{tool: editedExistingFile|newFileCreated|readFile|…, path, diff, content}`.
  `api_req_started` text is JSON `{request, tokensIn, tokensOut, cost, cancelReason?}`.
- `tasks/<id>/task_metadata.json`: `{files_in_context[{path, record_state, record_source: read_tool|user_edited|cline_edited|file_mentioned, cline_read_date, cline_edit_date}],
  model_usage[{ts, model_id, model_provider_id, mode}], environment_history[{ts, os_name, …, host_name, host_version, cline_version}]}`
  [source: `legacy:apps/vscode/src/core/context/context-tracking/ContextTrackerTypes.ts`].
- `context_history.json` holds context-truncation edits. aigrep can ignore it.

### SDK session (store C)

- Manifest `<id>.json`: zod-validated, `version: 1` [source: `main:sdk/packages/core/src/session/models/session-manifest.ts`]:
  `session_id, source, pid, started_at (ISO), ended_at?, exit_code?, status, interactive, provider, model, cwd,
  workspace_root, team_name?, enable_tools, enable_spawn, enable_teams, prompt?, metadata? (title, importedFrom, …), messages_path?, compaction_path?`.
  Ids are `${Date.now()}_${nanoid(5)}` [source: `main:sdk/packages/core/src/session/services/persistence-service.ts` l.~108].
- Messages `<id>.messages.json` [source: `main:sdk/packages/core/src/services/session-data.ts` `buildMessagesFilePayload`]:
  `{version: 1, updated_at, agent: lead|subagent|teammate, sessionId, taskType?, origin, messages: MessageWithMetadata[], system_prompt?}`.
  Each message is `{id?, role: user|assistant, content: string | ContentBlock[], ts? (epoch ms), modelInfo?{id, provider}, metrics?{inputTokens, outputTokens, cost, …}, metadata?}`.
  The block types are `text | file{path, content} | image | media | tool_use{id, name, input} | tool_result{tool_use_id, name, content, is_error?} | thinking | redacted_thinking`
  [source: `main:sdk/packages/shared/src/llms/messages.ts`]. Built-in tool names: `read_files, search_codebase, run_commands,
  fetch_web_content, apply_patch, editor, skills, ask_question, submit_and_exit`
  [source: `main:sdk/packages/core/src/extensions/tools/constants.ts`].
- `sessions.db` table `sessions` mirrors the manifest (`session_id PK, source, started_at, ended_at, status, provider, model, cwd,
  workspace_root, parent_session_id, is_subagent, prompt, metadata_json, messages_path, updated_at, …`). Also in the db:
  `subagent_spawn_queue`, `schedules`, `schedule_executions` [source: `main:sdk/packages/shared/src/db/sqlite-db.ts`].
  There is no `user_version` pragma. Columns are added through `LEGACY_MIGRATIONS` (`PRAGMA table_info` checks).
  **The db is only an index.** Missing rows are "re-adopted" from the on-disk manifest
  [source: `main:sdk/packages/core/src/session/stores/session-manifest-store.ts` `resolveSessionRow`], so aigrep can
  build everything from the JSON files and never open the db.
- Cline can also **import** Claude Code, Codex and opencode sessions into C, tagging them `metadata.importedFrom{tool, sourceSessionId, sourcePath}`
  [source: `main:sdk/packages/core/src/services/session-import/service.ts`]. aigrep should skip those or dedupe them against the
  `cla`/`cdx`/`opc` adapters.

## Field mapping to `Session` / `Message`

| aigrep field | Legacy (A/B) | SDK (C) |
|---|---|---|
| `id` | dir name / `HistoryItem.id` | `session_id` |
| `project` | `HistoryItem.cwdOnTaskInitialization`. Fallback: `shadowGitConfigWorkTree`, or the common prefix of `task_metadata.files_in_context[].path`. Very old tasks may have none, so treat them as orphans | `cwd` (or `workspace_root`) |
| `project_exists` | stat of the above | stat of the above |
| `branch` | regex `latestGitBranchName` in the first user turn's `<environment_details>`. Absent from Cline's metadata | `latestGitBranchName` in `system_prompt` (`# Workspace Configuration`) if it was persisted. Absent from the manifest |
| `model` | `HistoryItem.modelId`, otherwise the last `task_metadata.model_usage[].model_id`, otherwise `ui_messages[].modelInfo` | `model` (+ `provider`), and per message `modelInfo.id` |
| `started` | `HistoryItem.ts`, or the first `ui_messages[].ts` | `started_at` |
| `duration` | last `ui_messages[].ts` − first | `ended_at` − `started_at`, or the last message `ts` − `started_at` |
| User / Agent text | `say: task \| user_feedback \| text \| completion_result`, `ask: followup \| plan_mode_respond` (prefer `ui_messages.json`) | `text` blocks by `role` |
| Tool | `say: tool` (JSON), `api_req_*` (skip) | `tool_use` / `tool_result` |
| Shell | `say/ask: command` + `command_output` | `run_commands` `tool_use.input` + `tool_result` |
| Diff | `ClineSayTool.diff` (`editedExistingFile`), `user_feedback_diff` | `apply_patch` / `editor` inputs |
| Code | fenced blocks in text | fenced blocks in text |
| `files_touched` | `ClineSayTool.path`, `task_metadata.files_in_context[].path` (edited or read) | `file` blocks, `read_files`/`editor`/`apply_patch` paths |

## Resume

- **Store C (SDK):** `cline --id {id}`, run from the project dir. Optional: `--cwd <path>`, `--tui`
  [source: `main:apps/cli/src/commands/program.ts` `.option("--id <session-id>", "Resume an existing session by ID")`;
  `main:apps/cli/src/main.ts` l.~765-780; docs: `main:docs/cli/cli-reference.mdx` l.38/94, `docs/cli/agent-teams.mdx` "cline --id <session-id>"].
  When `--cwd` is omitted, the cwd defaults to `process.cwd()` (main.ts l.~901). It requires the `cline` CLI
  (`npm i -g cline`) to be installed. The CLI looks the id up in the shared local store
  (`getSessionRow`, `forceLocalBackend: true`), so an id started in the VS Code next bundle should resume in the
  terminal too. **That is [inferred] from the shared store and not tested.** `cline history` is the interactive picker.
  The CLI 3.0.3 changelog mentions `--taskId` and `--continue`, but neither exists in 3.0.76's source or reference. Treat them as removed.
- **Stores A/B (legacy):** **no CLI resume.** No CLI code path reads `tasks/<id>/` or `taskHistory.json`
  (grep across `main:apps/cli/src` and `main:sdk/packages/core/src` finds nothing). Legacy tasks reopen only from the extension's History
  panel, which the next bundle also lists and resumes [docs: `main:docs/core-workflows/task-management.mdx` "Task History"].
  The plan's reason string still fits here.
- Resume is therefore **per session, not per adapter**. `AdapterInfo { resume, no_resume_why }` cannot express it
  as written. The adapter needs a per-store or per-session resume (or two `AdapterInfo` rows).

## Read-only safety

- **JSON files (A, B, C):** nothing holds a lock. Legacy `ui_messages.json` is written with `atomicWriteFile` (temp file + rename)
  [source: `legacy:apps/vscode/src/core/storage/disk.ts` l.~335]. SDK manifests and messages files are written with plain
  `writeFileSync`, which is **not atomic** [source: `session-manifest-store.ts` `writeSessionManifest`, `persistSessionMessages`].
  A read can catch a half-written file while a session is live. Parse defensively, skip on a JSON error, and retry on the next
  (mtime, size) change.
- **`sessions.db`:** `PRAGMA journal_mode = WAL; busy_timeout = 5000` [source: `main:sdk/packages/shared/src/db/sqlite-db.ts` l.355].
  Reading a WAL db, even with `SQLITE_OPEN_READONLY`, needs to create or write the `-shm` file. That violates "no write ever
  lands in a harness store". **Recommendation: do not open `sessions.db`.** The manifests carry every field (see above).
  If the db is ever needed, copy `sessions.db` and `-wal` to a temp dir first, or open with `?immutable=1` and accept stale reads.
- **Legacy `state.vscdb`:** not needed (see the correction under store A).

## Support level

The evidence backs **more than** `plan.md`'s "partial":

- All three stores are documented, versioned (C) or stable (A/B) JSON. They have explicit ids, cwd, model, timestamps,
  and rich role and tool structure.
- A real resume command exists for C, the store that new tasks go to as the SDK rollout reaches 100%.

Recommendation: **full**, provided aigrep supports per-session resume (C resumable via `cline --id {id}`, A/B showing
"reopen from the task history panel"). If `AdapterInfo` stays one resume per adapter, keep **partial**. Either way,
show an adapter warning for an unknown manifest or messages `version` ≠ 1.

## Fixture plan

No live store exists here. Hand-write a secret-free fixture from the schemas above, then replace it with a real capture when one is available:

```
fixtures/cln/
  vscode-globalStorage/saoudrizwan.claude-dev/          # store A
    state/taskHistory.json                              # 2 items: one with cwdOnTaskInitialization → existing dir, one → missing dir (orphan)
    tasks/1733800000000/{api_conversation_history,ui_messages,task_metadata}.json
        # ui_messages: say task, text, reasoning, tool{editedExistingFile + diff}, command + command_output, completion_result, ask followup, api_req_started (skip)
    tasks/1733800500000/...                             # orphan; XML-tool-call api history; no modelId (fallback to task_metadata.model_usage)
  cline-home/data/                                      # stores B + C under a fake CLINE_DIR
    state/taskHistory.json + tasks/1733801000000/...    # store B (JetBrains); same id as an A item, to test dedupe
    sessions/1733802000000_ab12c/1733802000000_ab12c.json            # manifest v1, source "cli"
    sessions/1733802000000_ab12c/1733802000000_ab12c.messages.json   # text, thinking, tool_use run_commands + tool_result, apply_patch, file block
    sessions/1733803000000_cd34e/…                      # source "vscode", metadata.importedFrom (should be skipped or deduped)
    sessions/1733804000000_ef56g/…                      # messages file truncated mid-JSON (defensive-parse test)
    db/sessions.db                                      # optional: present but must never be opened (assert untouched mtime and no -shm)
```

To capture a real one: install the CLI in a throwaway `HOME` (`CLINE_DIR=$(mktemp -d) cline --data-dir … -P <local provider> "…"`),
and run the extension once with `cline.rollout.bundleOverride` set to `legacy`, then to `next`. Scrub `providers.json` / `secrets.json`
(never copy them) and any absolute paths before committing.

## Where sources are silent

- Per-editor app-data folder names for Cursor, Windsurf, VSCodium and Antigravity, plus portable mode and `--user-data-dir`. These come from VS Code conventions, not from Cline.
- Whether `cline --id` resumes a session started in the VS Code next bundle (the shared store implies it does, but nothing tests or documents it).
- Whether `system_prompt` is always persisted in the messages file (it is optional), so branch recovery for store C is best-effort.
- A JetBrains plugin build that runs the next bundle. The SDK source references a JetBrains `source`, but the JetBrains plugin itself is not in this repo.
- Any schema version marker for the legacy JSON files (there is none).

## What aioptim's rules need

Added 2026-12-24 for ticket 10, from the source at `9989d14` and, for the older extension, `7761370`.
**Not checked on a real session.**

Sessions (store C), `sessions/<id>/<id>.messages.json`:

- **Tokens.** `metrics` on each assistant message. `inputTokens` counts the cached tokens too, so the
  fresh input is what is left without `cacheReadTokens` and `cacheWriteTokens`.
- **Compaction** removes messages with their tokens. The first message then has
  `metadata{kind: "compaction", usageBefore}`: the sum of what was removed, for all models together. A
  fork made after that copies the sum, and aioptim then counts it twice.
- **Model.** `modelInfo.id` on the message, or `model` in the manifest.
- **Forks** keep the time and tokens of a message, so aioptim knows a response by those.
- **Subagents.** `<agent>.messages.json` in the folder of the parent, without a manifest.
- **Imports.** The manifest has `metadata.importedFrom`; aioptim skips the session.
- **Results.** `read_files`, `run_commands` and others give one `{query, result, error, success}` for
  each thing asked for, as JSON. A failed command has the error `Command exited with code N`.
- **Refusals.** An error that ends with `NOT a tool or system failure. Clarify with user before
  proceeding.`
- **Times.** Each message has one. A result's can include the wait for the user to allow the tool, and
  `duration` is in the type of a result but never written, so slow commands aren't found.
- **Read ranges.** `start_line` and `end_line`; a cut result says `[Showing lines a-b of N. …]`.
- **MCP tools** are named `server__tool`.

Older tasks (stores A and B), `tasks/<id>/`:

- **Tokens.** `ui_messages.json`, `say: "api_req_started"`, whose text is JSON. `tokensIn` leaves out the
  cached tokens. `deleted_api_reqs` and `subagent_usage` are sums, of what the user took back and of a
  subagent's calls.
- **Model.** `modelInfo.modelId` on the assistant message.
- **Project.** In the environment details, `# Current Working Directory (…) Files`, or
  `cwdOnTaskInitialization` in `state/taskHistory.json`.
- **Errors.** Only in the text: `The tool execution failed with the following error:`, `The user denied
  this operation.`, `Command failed with exit code N.` Older versions don't give the exit code.
- **Tools** can be written as XML in the text of the answer, and their results as text.
- **Times.** As for sessions.
- **Read ranges.** `start_line` and `end_line`; a cut result says `(Showing lines a-b of N total. …)`.
