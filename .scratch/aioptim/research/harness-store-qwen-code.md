# Harness store: Qwen Code (`qwn`)

Researched for: `.scratch/aigrep/issues/25-harness-store-qwen-code.md`
Date: 2026-12-10

## Sources and method

- **Primary source: the Qwen Code source.** `QwenLM/qwen-code` was cloned at `main` commit
  `fc72147eb82aca1c5fdddb6de8487766bdcec85d` (2026-12-11 +0800). That is the published CLI
  `@qwen-code/qwen-code` **v0.29.8** (released 2026-12-09 per `CHANGELOG.md`). Every file below
  is cited as a path at that commit,
  `https://github.com/QwenLM/qwen-code/blob/fc72147eb82aca1c5fdddb6de8487766bdcec85d/<path>`.
- **Official user docs** in the same repo: `docs/users/common-workflow.md` ("Resume previous
  conversations") and the generated `CHANGELOG.md`.
- **Starting point:** aikill's path research
  (`tinesoft/aikill` `develop`, `.scratch/aikill/research/agent-path-qwen.md`, checked against
  v0.21.10). Every path claim it makes that aigrep relies on was re-checked against v0.29.8 and
  still holds.
- **No local store.** The research sandbox has no `~/.qwen` and no Windows mount (`/mnt/c`), so
  nothing here comes from a real store on this machine. Record shapes are taken from the writer
  code and from the repo's own fixtures.

Qwen Code is a fork of Gemini CLI (most core files still say `Copyright 2025 Google LLC`). Its
**session store has diverged completely from Gemini CLI's**: it uses per-record JSONL under
`projects/<sanitized-cwd>/chats/`, not Gemini's `tmp/<hash>/chats/session-*.json`. Do not share a
parser with the `gem` adapter.

## Store location

### Root resolution

`packages/core/src/config/storage.ts`:

- `Storage.getGlobalQwenDir()` resolves to `$QWEN_HOME` if set (`~` expanded). Otherwise it is
  `path.join(os.homedir(), '.qwen')`, falling back to `os.tmpdir()/.qwen` if there is no home
  directory.
- `Storage.getRuntimeBaseDir()`: the session data lives under the **runtime base dir**, whose
  documented priority is "pinned runtime context > `QWEN_RUNTIME_DIR` env var > configurable
  context > `setRuntimeBaseDir()` value > `getGlobalQwenDir()`". `setRuntimeBaseDir` gets the
  `advanced.runtimeOutputDir` setting (`packages/cli/src/config/config.ts:1453`). The schema in
  `packages/cli/src/config/settingsSchema.ts` describes it as "Custom directory for runtime
  output (temp files, debug logs, **session data**, ...). Config files remain at ~/.qwen (or
  QWEN_HOME if set). Env var QWEN_RUNTIME_DIR takes priority." A relative value is resolved
  **against the project root**. So `runtimeOutputDir: ".qwen"` gives a *project-local* store at
  `<project>/.qwen/projects/...`.
- `Storage#getProjectDir()` = `<runtimeBase>/projects/<sanitizeCwd(projectRoot)>`.
- The chats dir is `<projectDir>/chats` (`packages/core/src/services/chatRecordingService.ts:1548`,
  `packages/core/src/services/sessionService.ts:1052`). Archived sessions go to
  `<projectDir>/chats/archive/` (`sessionService.ts:1056`).
- `sanitizeCwd()` (`packages/core/src/utils/paths.ts:431`): on Windows the path is lowercased
  first. Then every `[^a-zA-Z0-9]` becomes `-`. This is **lossy**: the directory name cannot be
  turned back into a path. Take the project from each record's `cwd` field instead (see below).

### Per OS (defaults, no overrides)

| OS | Session files |
|---|---|
| macOS | `~/.qwen/projects/<sanitized-cwd>/chats/<sessionId>.jsonl` (e.g. `-Users-alice-dev-my-app`) |
| Linux | `~/.qwen/projects/<sanitized-cwd>/chats/<sessionId>.jsonl` |
| Windows | `%USERPROFILE%\.qwen\projects\<sanitized-lowercased-cwd>\chats\<sessionId>.jsonl` (e.g. `c--users-alice-dev-my-app`) |
| WSL, Linux-side qwen | same as Linux, in the WSL home |
| WSL, seeing a Windows-side store | `/mnt/c/Users/<user>/.qwen/projects/.../chats/*.jsonl`; its `cwd` values are Windows paths (`C:\...`) |

No XDG, `~/Library` or `%APPDATA%` path is used anywhere; it is always `os.homedir()`. The
**source is silent on WSL**: there is no WSL-specific code. The WSL rows are inferred from how
Node's `os.homedir()` behaves.

Globs for `AdapterInfo.store_globs`:

- `~/.qwen/projects/*/chats/*.jsonl`
- `~/.qwen/projects/*/chats/archive/*.jsonl`
- `$QWEN_RUNTIME_DIR/projects/*/chats/*.jsonl` when that variable is set, and
  `$QWEN_HOME/projects/*/chats/*.jsonl` when that one is set

`advanced.runtimeOutputDir` lives in `~/.qwen/settings.json` or a workspace
`<project>/.qwen/settings.json`. aigrep can read it read-only to find a relocated store. When the
value is relative there is one store per project, so global discovery cannot find it unless aigrep
already knows the project paths.

File name filter: `SESSION_FILE_PATTERN = /^[0-9a-fA-F-]{32,36}\.jsonl$/`
(`packages/core/src/services/session-cursor-utils.ts:9`). The same folder also holds sidecars,
which aigrep must skip as sessions:

- `<id>.title.json` holds the session title. It is optional and handy for display
  (`session-title-sidecar.ts`).
- `<id>.runtime.json` is a live-status sidecar (`Storage#getRuntimeStatusPath`).
- `*.jsonl.maintenance` and other files also appear there.

Subagent transcripts are stored separately, under `<projectDir>/subagents/<sessionId>/`
(`packages/core/src/agents/agent-transcript.ts:11,75`). They are not needed for the MVP.

**The mock is wrong.** `Main.dc.html` gives the store as `~/.qwen/tmp`. `~/.qwen/tmp/<sha256(cwd)>/`
exists, but it holds ephemeral state only (checkpoints, tool-results, shell history:
`Storage#getProjectTempDir`). There are no transcripts in it.

## Format and schema

- **JSONL, one file per session, append-only.** Each line is one `ChatRecord`
  (`packages/core/src/services/chatRecordingService.ts:474`). Records form a tree through
  `uuid` / `parentUuid`; `parentUuid: null` marks the root. Rewinds and branch points make it a
  tree rather than a list. For display, walking the file in order is close enough. A strict
  reading follows the `parentUuid` chain back from the last record.
- **Common fields on every record** (`createBaseRecord`, `chatRecordingService.ts:2697`):
  `uuid`, `parentUuid`, `sessionId`, `timestamp` (ISO 8601 UTC), `type`, `provenance`, `cwd`,
  `version` (the CLI version), and `gitBranch` (optional).
- **`type`** is one of `user`, `assistant`, `tool_result` or `system`. **`subtype`** is an open
  set with about 50 values today: `chat_compression`, `slash_command`, `at_command`,
  `custom_title`, `session_model`, `rewind`, `notification`, `mid_turn_user_message`,
  `realtime_message`, `agent_message`, `managed_session_header_v1`, and others.
- **`message`** is a Google GenAI `Content` object, `{role: "user"|"model", parts: Part[]}`. Each
  part is one of:
  - `{text}`
  - `{text, thought: true}` (reasoning)
  - `{functionCall: {id, name, args}}`
  - `{functionResponse: {id, name, response}}`
- **Assistant metadata:** `model` (`recordAssistantTurn`, `chatRecordingService.ts:4279`),
  `usageMetadata` and `contextWindowSize`. User records can carry `executionContext.modelId`.
- **`toolCallResult`** sits on `tool_result` records: `{callId, status, resultDisplay, error?,
  ...}` (`ToolCallResponseInfo`, `packages/core/src/core/turn.ts:277`). `resultDisplay` is a
  string or a tagged object. The two shapes that matter to aigrep are:
  - `FileDiff` `{fileDiff, fileName, filePath?, originalContent, newContent, diffStat?}`
    (`packages/core/src/tools/tools.ts:1089`), where `fileDiff` is a unified diff
  - `ShellResultDisplay` `{type: "shell_result", text, output, directory, exitCode, ...}`
    (`packages/core/src/utils/shell-result.ts:7`)
- **No schema version marker.** There is no file header or schema version; the only marker is
  the per-record `version` (the CLI version). The one versioned variant is the *Managed* transcript
  used by the private `packages/qwen` ("qwen-code-next", Harness kernel). Its first lines are
  `type: "system"` records with `subtype: "managed_session_header_v1"` / `..._event_v1` /
  `..._commit_v1` (`packages/core/src/utils/sessionStorageUtils.ts:897`). The adapter should flag
  those files with an adapter warning, not guess at them.
- **Corruption that really happens:** a truncated last line while qwen is writing, and lines
  where two records are glued together as `}{`. Qwen itself recovers from the latter
  (`packages/core/src/utils/jsonl-utils.ts:77`, CHANGELOG #3656). Parse line by line and skip
  what you cannot parse.

Real examples in the repo, both Apache-2.0 and secret-free:

- `integration-tests/fixtures/chat-transcript-contract/v1/cases/representative/chat-records.jsonl`
  (4 lines: user, thought+text, functionCall, tool_result)
- `packages/qwen/e2e/fixtures/sessions/{text,multi-turn,tool-call,compressed}.jsonl`. These use
  v0.29.2 records with `{{PROJECT}}` placeholders.

## Mapping to aigrep's `Session` / `Message`

| aigrep field | Qwen source |
|---|---|
| `id` | the `sessionId` field, which equals the file stem |
| `project` | `cwd` of the first record. For a worktree session it is `<repo>/.qwen/worktrees/<slug>`; qwen maps that back to the repo root itself (`sessionService.ts:1186`). Never decode it from the directory name. |
| `project_exists` (orphan) | `Path::exists(cwd)` |
| `branch` | `gitBranch` (optional; absent outside git) |
| `model` | `model` on `assistant` records, or `executionContext.modelId`. A `system`/`session_model` record marks a model switch. Use the last value seen, or the most common one. |
| `started` | `timestamp` of the first record |
| `duration` | last `timestamp` - first. There is no session-end record; the **sources are silent** on any explicit duration. |
| title (display) | `<id>.title.json` sidecar, or the last `system`/`custom_title` record, or the first user text |

Role mapping (aigrep `Role`):

- **User**: `type:user` with `text` parts and no `subtype`. Skip the ones with
  `agent_message`/`agent_mention`/`notification` subtypes; they are not real prompts, per the
  comment at `chatRecordingService.ts:538`. `slash_command` / `at_command` are optional.
- **Agent**: `type:assistant` text parts. Drop parts with `thought: true`, or keep them as hidden
  text.
- **Tool**: `type:assistant` `functionCall` parts, with tool name and args, plus `tool_result`
  records whose `resultDisplay` is not a diff or shell result. Tool names are in
  `packages/core/src/tools/tool-names.ts`: `read_file`, `edit`, `write_file`,
  `run_shell_command`, ...
- **Shell**: a `functionCall` with name `run_shell_command` (`args.command`), paired by `id` with
  the `tool_result` whose `resultDisplay.type == "shell_result"`. That gives `shell_output` from
  `output`/`text` and also `exitCode`.
- **Diff**: a `tool_result` whose `resultDisplay` has `fileDiff`. Put it in `diff_lines`; put
  `filePath`, or `fileName`, in `files_touched`.
- **Code**: fenced blocks inside assistant text. Qwen has no separate code record.
- **files_touched**: also take it from the `functionCall.args` of `read_file`/`edit`/`write_file`
  (key `file_path`/`path`; the exact key varies by tool and was not verified for every tool).

## Resume

**There is a resume flag, and there has been one since at least v0.5.0 (2025-12-13).**

- `packages/cli/src/config/top-level-options.ts:398-413` defines `--resume`/`-r <id>` ("Resume a
  specific session by its ID. Use without an ID to show session picker."), `--continue`/`-c`
  (the most recent session for the current project), and `--fork-session`.
- The CLI prints the resume command on exit:
  `To continue this session, run\nqwen --resume ${sessionId}`
  (`packages/cli/src/ui/startInteractiveUI.tsx:455`).
- The user docs cover `--continue` and `--resume` in `docs/users/common-workflow.md`.
- In the CHANGELOG, v0.5.0 has "show session resume command on exit (#1219)" and v0.5.1 has
  "add -r and -C aliases for --resume and --continue (#1286)".

**It must be run from the project directory.** `--resume <id>` looks the session up through
`SessionService(cwd)` (`packages/cli/src/config/config.ts`, around line 2003). That service reads
`projects/<sanitizeCwd(cwd)>/chats/` and rejects any session whose recorded `cwd` hashes to a
different project (`sessionBelongsToCurrentProject`, `sessionService.ts:1186`). Run anywhere
else, it exits with "No saved session found with ID ...".

- **Template:** `qwen --resume {id}`, run with cwd = the session's project. If the project is an
  orphan, resume is not possible: the lookup is keyed by cwd. Show this reason:
  "project folder no longer exists".
- **Windows-side store seen from WSL:** resume needs the Windows `qwen` and a Windows cwd. aigrep
  should disable resume for these sessions or tell the user.

**This corrects `plan.md`**, which says `none: "no resume flag yet"`. The mock says the same
(`res:null, why:'no resume flag yet'`). Both are out of date.

## Read-only safety

- Transcripts are plain files that qwen appends to (`fs.appendFileSync` / `fs.promises.appendFile`
  in `packages/core/src/utils/jsonl-utils.ts`). There is no SQLite, no WAL and no LevelDB, and no
  OS-level lock on the `.jsonl` itself. aigrep can open them read-only at any time.
- Qwen coordinates its own writers with lock files at
  `<runtimeBase>/tmp/session-writer-locks/<id>.lock`
  (`packages/core/src/services/session-writer-lease.ts:1709`) and an archive write fence. aigrep
  must **never** create, take or delete those files. Reading the transcript does not need them.
- Expect a partial last line while qwen runs. The (mtime, size) incremental re-parse plus
  skipping a bad tail line covers it.
- Qwen moves files itself: archiving sends a session to `chats/archive/`, and deleting removes the
  file plus its sidecars. The watcher has to handle renames.
- **Retention:** the source is ambiguous here. aikill's research found `general.cleanupPeriodDays`
  (default 30) age-sweeping file-history. At v0.29.8 the setting descriptions found in this pass
  mention OpenAI logs and file history, but no description was found that says chats are
  auto-deleted. Treat transcripts as long-lived, but do not rely on that.
- Recording can be turned off with `general.chatRecording: false` (default `true`,
  `packages/cli/src/config/settingsSchema.ts:825`). When it is off there is simply no file.

## Support level

**Recommend `full`** rather than plan.md's `experimental`.

- **Why `full`:**
  - The format is documented in source as a typed interface, and the repo ships contract
    fixtures.
  - Every `Session` field aigrep needs is present per record: `cwd`, `gitBranch`, `model`,
    `timestamp`.
  - Diffs and shell output are structured.
  - There is a stable, documented `--resume <id>`.
- **Risk to note:** the project ships very fast (0.0.2 to 0.29.8 in 16 months) and the subtype
  set keeps growing. Parse defensively: ignore unknown `subtype`s and flag Managed
  (`managed_session_header_v1`) transcripts with an adapter warning. If the team wants a margin
  for that churn, `partial` is defensible. `experimental` is not supported by the evidence.

## Fixture plan

The fixture is 3 small sessions, written by hand to match the `ChatRecord` shape above. They are
modelled on the repo's Apache-2.0 fixtures, so no real store and no API key are needed. Lay them
out as:
`fixtures/qwn/.qwen/projects/-work-demo/chats/<uuid>.jsonl`. Tests set `QWEN_HOME` to
`fixtures/qwn/.qwen`.

1. `aaaaaaaa-...-0001.jsonl`, the full roles case:
   - user text
   - assistant text with a fenced `rust` block (Code)
   - a `thought` part (must be hidden)
   - `functionCall run_shell_command {command:"cargo test"}`, then a `tool_result` with a
     `shell_result` display (Shell)
   - `functionCall edit {file_path}`, then a `tool_result` with a `FileDiff` display (Diff,
     files_touched)
   - `functionCall read_file`, then a plain `tool_result` (Tool)

   Records carry `gitBranch: "main"`, `model: "qwen3-coder-plus"` and `cwd: "/work/demo"`.
2. `aaaaaaaa-...-0002.jsonl`, the orphan and robustness case: `cwd: "/nonexistent/old"`, no
   `gitBranch`, a `system`/`chat_compression` record, an unknown `subtype`, one `}{`-glued line
   and a truncated last line. Add a `...-0002.title.json` sidecar.
3. `chats/archive/aaaaaaaa-...-0003.jsonl`, an archived session with a Windows `cwd`
   (`C:\\work\\demo`) and a lowercased directory name. Optionally add one Managed-header file,
   to check that it produces a warning.

To refresh the fixture from a real run:
`QWEN_HOME=$(mktemp -d) qwen -p "..." --yolo` in a scratch repo with any OpenAI-compatible key.
Copy the `chats/*.jsonl`, then scrub `cwd`, `usageMetadata` and any `executionContext.authType`
before committing.

## Where sources are silent or unverified

- WSL behaviour (the source has no WSL code; the rows above are inferred).
- Any explicit session duration or end marker (there is none; use timestamps).
- Whether housekeeping ever prunes `chats/`. No such description was found, but the cleanup code
  was not read line by line.
- Real on-disk samples: there was no local store to inspect. The shapes come from the writer code
  and the repo fixtures.
- The exact argument key for file paths in every tool's `functionCall.args`. Only the tool names
  were verified.

## What aioptim's rules need

Added 2026-12-24 for ticket 13, from the source at `1199ed4` (v0.31.1). **Not checked on a real session.**

- **Tokens.** `usageMetadata` on each `assistant` record. `promptTokenCount` includes
  `cachedContentTokenCount`, and Anthropic's cache writes too, which are not recorded apart: they
  count as fresh input. OpenAI-style providers have the reasoning in `candidatesTokenCount`, Gemini
  beside it, so the output is `totalTokenCount - promptTokenCount`.
- **Requests outside the conversation** (compaction, the permission classifier) have no `assistant`
  record. Their tokens are in `system`/`ui_telemetry` records, event `qwen-code.api_response`, with
  `timing_excluded`, `permission_classifier` or a `prompt_id` that starts with `compress-`. Every other
  `api_response` repeats an `assistant` record.
- **Telemetry moved.** Newer versions write the `ui_telemetry` records to `chats/<id>.telemetry.json`,
  which is JSONL despite its name.
- **Errors.** The model sees `functionResponse.response.error` in place of `output`.
  `toolCallResult.status` is `success`, `error` or `cancelled`; `executionStatus` `not_started` means it was
  refused. Shell text has an `Exit Code: N` line. Current versions call exit code 1 of a search
  command a success; older ones call every exit code a success.
- **Times.** The records' times include the wait for permission. `tool_lifecycle` events have
  `startedAt` and `endedAt` without it.
- **Reads.** `read_file` with `file_path`, `offset` (from 0) and `limit`. A cut result starts with
  `Showing lines A-B of N total lines.`
- **Subagents.** `projects/<p>/subagents/<parent id>/agent-<id>.jsonl`. The response and each of its tool
  calls are records of their own, without a model, which is in `agent-<id>.meta.json`.
- **Branches.** `/branch` copies the records with their `uuid`.
- **Rewinds** stay in the file: the calls were billed.
- **Later rules.** An edit has `old_string` and `new_string`. An empty search starts with `No matches found` or
  `No files found`. The head of a read that was cut has the number of lines in the file. A subagent's kind is
  `agentType` in its `.meta.json`. The wait for permission is `startedAt` of `tool_lifecycle` minus the time of
  the response, counted only for a tool that was asked for alone.
- **Add-ons.** aioptim doesn't read this harness's own setup yet, so it doesn't note which it used.
