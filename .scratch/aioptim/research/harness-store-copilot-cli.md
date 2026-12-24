# Harness store: GitHub Copilot CLI (`cpc`)

Answers `.scratch/aigrep/issues/11-harness-store-copilot-cli.md`. This covers the standalone `copilot` binary
(npm `@github/copilot`), not the deprecated `gh copilot` extension. Researched 2026-12-10 against **v1.0.124**.

## Sources

| tag | source | how it was read |
|---|---|---|
| **[help]** | Help text built into `copilot` 1.0.124 (`copilot help config`, `help sessions`, `help environment`) | Read statically with `strings` from `prebuilds/linux-arm64/cli-native.node` inside the SEA asset `copilot.tgz` of `@github/copilot-linux-arm64@1.0.124`. The binary was never run. |
| **[schema]** | `schemas/session-events.schema.json` (190 event types) and `schemas/api.schema.json`, shipped in the same package | JSON, read directly |
| **[rt]** | `prebuilds/linux-arm64/runtime.node` (the Rust runtime): SQL DDL, error strings | `strings` |
| **[cl]** | `changelog.json`, shipped in the package (539 versions, 0.0.328 to 1.0.124) | JSON, read directly |
| **[docs-dir]** | https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-config-dir-reference | Only the search-engine summary. WebFetch was rate-limited. |
| **[docs-data]** | https://docs.github.com/en/copilot/concepts/agents/copilot-cli/chronicle and https://docs.github.com/en/copilot/concepts/security-governance-and-network-settings/session-data | Same: search summary only |
| **[aikill]** | https://github.com/tinesoft/aikill/blob/develop/.scratch/aikill/research/agent-path-copilot.md | Fetched; re-verified below |

How to get the package: `npm pack @github/copilot-<platform>-<arch>@<ver>` gives a Node SEA binary, `package/copilot`.
The app sits inside it as a SEA asset named `copilot.tgz`. That asset is a gzip whose 8-byte LE length prefix comes
right after the name. It holds `app.js`, `cli-main.js`, `schemas/` and `prebuilds/`. At runtime the CLI unpacks this to
`$COPILOT_CACHE_HOME/pkg/<platform>/<version>/`. No real store exists on this machine (`~/.copilot` is absent), so
nothing below comes from inspecting live data.

## 1. Store location

**Root.** `$COPILOT_HOME`, which defaults to `$HOME/.copilot` [help: "`COPILOT_HOME`: override the directory where
configuration and state files are stored; defaults to `$HOME/.copilot`"]. In the JS, session-state paths resolve from
`[--config-dir, $COPILOT_HOME, os home]` in that order (`cli-main.js`: `k7(e){return[e?.configDir??null,
process.env.COPILOT_HOME??null,x.pathOsHomeDir()]}`). `--config-dir` is deprecated in favour of `COPILOT_HOME` [cl 1.0.40].

| OS | Sessions directory |
|---|---|
| macOS | `~/.copilot/session-state/<session-id>/` |
| Linux | `~/.copilot/session-state/<session-id>/` |
| Windows | `%USERPROFILE%\.copilot\session-state\<session-id>\` (home dir + `.copilot`; [aikill]. The native code reads `USERPROFILE`/`HOMEDRIVE`, but [help] only ever says `$HOME/.copilot`) |
| WSL, Windows-side store | `/mnt/c/Users/<user>/.copilot/session-state/` (inferred from the Windows path. **Sources are silent** on WSL.) |

- **XDG does not apply.** [help, "XDG base directories"]: "XDG_CONFIG_HOME and XDG_STATE_HOME do not move Copilot
  CLI's files … Older versions used the XDG variables: when COPILOT_HOME is unset, the CLI moves their `.copilot` data
  into `~/.copilot` at startup." So a store that was never migrated may still be at `$XDG_STATE_HOME/.copilot/` or
  `$XDG_CONFIG_HOME/.copilot/` (the runtime has `src/native/cli/persistence/xdg_migration.rs`; see also [cl 1.0.107,
  0.0.421]). aigrep should glob these as fallbacks, Linux only.
- **No project-local store.** `.github/copilot/settings*.json` holds settings, not sessions [help].
- **Cache is separate** (`COPILOT_CACHE_HOME`: `~/Library/Caches/copilot`, `%LOCALAPPDATA%\copilot`,
  `$XDG_CACHE_HOME/copilot`). It holds no sessions [help].
- **Remote/cloud sessions** live in the user's GitHub account, not on disk, until pulled locally [help "Sync"].

The mock path `~/.copilot/session-state` is **correct**.

## 2. Format and schema

[help]: "Each local session is a directory, ~/.copilot/session-state/<session-id>/ … with its event log
(events.jsonl), metadata (workspace.yaml), plan (plan.md), the database the agent's sql tool uses (session.db),
checkpoints/ and files/. session-store.db indexes sessions for search. These files are not encrypted."
[docs-dir] and [docs-data] say the same thing.

| file | format | use for aigrep |
|---|---|---|
| `session-state/<id>/events.jsonl` | JSONL, one `SessionEvent` per line | **primary transcript source** |
| `session-state/<id>/workspace.yaml` | YAML | metadata: cwd, git_root, branch, name, timestamps |
| `session-state/<id>/plan.md` | Markdown | optional; agent's plan |
| `session-state/<id>/session.db` | SQLite (`todos`, `todo_deps`, agent-made tables) | ignore |
| `session-state/<id>/checkpoints/`, `files/` | compaction checkpoints, agent files | ignore (could index checkpoint summaries later) |
| `session-store.db` | SQLite + FTS5, cross-session index | optional fast listing. It can be rebuilt (`/chronicle reindex`), so don't depend on it. |

One session is one directory. The session id is a UUID and also the directory name (`workspace.yaml` `id`, and
`session.start.data.sessionId`).

### events.jsonl envelope [schema]
Every line has `{id (uuid), timestamp (ISO 8601), parentId (uuid|null, linked chain), type, data}` plus the optional
`agentId` (set for sub-agent events), `ephemeral`, `checkpoint` and `occurredAt`.
- Skip records with `checkpoint: true`. They are "replay checkpoint" copies, not original history.
- Records with `agentId` come from sub-agents. Keep them, but they are not top-level turns.
- **Schema version marker:** `session.start.data.version` (integer > 0, "Schema version number for the session event
  format"), plus `producer` and `copilotVersion`. Warn on an unknown `version`. Do not fail.
- [rt] errors: "session.start is not the first event" and "the trailing record requires repair". So the first
  line must be `session.start`, and the **last line can be partial** while the CLI writes. Tolerate a bad last line.
- [rt]: "Ignoring legacy flat session JSONL transcript(s); legacy flat session transcripts are no longer supported".
  Older CLIs wrote flat `session-state/<id>.jsonl` files. **Sources are silent on their schema.** Treat them as
  unsupported, or best-effort with an adapter warning.

### workspace.yaml [schema: api.schema.json `WorkspacesGetWorkspaceResult.workspace`]
`id` (required), `cwd`, `git_root`, `repository` ("owner/name"), `host_type` (github|ado), `branch`, `name`,
`client_name`, `user_named`, `summary_count`, `created_at`, `updated_at` (date-time), `remote_steerable`, `mc_task_id`,
`mc_session_id`, `mc_last_event_id`, `chronicle_sync_dismissed`. The runtime struct `WorkspaceMetadata` has 22
fields [rt], so expect keys beyond this list. Parse leniently.

### session-store.db [rt DDL]
It has `schema_version(version)`, `sessions(id, cwd, repository, host_type, branch, summary, created_at, updated_at)`,
`turns(session_id, turn_index, user_message, assistant_response, timestamp)`, `checkpoints(...)`,
`session_files(session_id, file_path, tool_name, turn_index)`, `session_refs(ref_type, ref_value)`, the FTS5
table `search_index(content, session_id, source_type, source_id)` and usage/forge tables. It is lossy: no tool or
shell output per message.

## 3. Mapping to aigrep fields

| aigrep field | source |
|---|---|
| `Session.id` | directory name = `session.start.data.sessionId` |
| `project` | `workspace.yaml cwd`, falling back to `session.start.data.context.cwd`. The latest `session.context_changed` wins, because cwd can change mid-session (`/cd`). `git_root` is also there. |
| `project_exists` / orphan | `!Path::new(cwd).exists()` ([aikill] uses `git_root` else `cwd`) |
| `branch` | `workspace.yaml branch`, falling back to `context.branch` on `session.start`/`session.resume`/`session.context_changed` (`WorkingDirectoryContext`: cwd, gitRoot, repository, branch, headCommit…) |
| `model` | `session.start.data.selectedModel`, then `session.model_change.data.newModel`, `assistant.message.data.model` and `session.shutdown.data.currentModel` |
| `started` | `session.start.data.startTime` (or `workspace.yaml created_at`) |
| `duration` | last event `timestamp` minus `startTime`. `session.shutdown` also carries `sessionStartTime`, but a session can be resumed, so prefer the last event. |
| name/title | `workspace.yaml name`; `session.title_changed.data.title` |

Messages, by role (field names from [schema]; tool names are **not** in the schema, so confirm them on the fixture):

| event `type` | aigrep `Role` | text / extras |
|---|---|---|
| `user.message` | User | `data.content`. Skip or flag when `source` is set (hidden skill injection), `agentAuthored`, or `isAutopilotContinuation`. `attachments[]` give files. |
| `assistant.message` | Agent | `data.content`. `reasoningText` is optional. Pull `code` from fenced blocks in `content`. Copilot has no separate code event (**sources silent** on any). One response can be split across chunks (`chunkIndex`/`chunkCount`, same `apiCallId`), so concatenate. |
| `tool.execution_start` + `tool.execution_complete` (joined on `toolCallId`) | Tool | `toolName`, `arguments`, `result.content` / `result.detailedContent`, `error`, `success` |
| same, when the tool is a shell (`shellToolInfo` present on start; `toolName` bash/powershell) | Shell | command from `arguments` / `shellToolInfo.displayCommand`. Output from the ordered `tool.shell_output` events (`sequence`, `stream`) or `result.content`. Exit code from `shellExecution.exitCode`. |
| same, when the tool edits files (`fileEdits[]` on complete) | Diff | `result.detailedContent` "preserv[es] complete content such as diffs for most tools". `fileEdits[].path` + `kind` (create/edit/delete) go into `files_touched` (experimental field). |
| `session.shutdown` | (metadata) | `codeChanges.filesModified[]`, `linesAdded/Removed`, `modelMetrics` |
| everything else (`*_delta`, `hook.*`, `permission.*`, `mcp.*`…) | skip | streaming deltas are ephemeral or redundant |

## 4. Resume

[help "Starting and resuming"]: `copilot --resume [value]` resumes "by session ID, ID prefix, task ID or name". `-r` is
short for `--resume` [cl 1.0.60]; `--resume=<id>` works [cl 1.0.69, 1.0.83]; `copilot --continue` resumes the most recent.

- **Command:** `copilot --resume {id}`. This **matches** plan.md's "verify" entry and the mock's `copilot --resume {id}`.
- It can run from any directory: "--resume [switches] to the working directory recorded for the resumed session"
  unless `COPILOT_DISABLE_RESUME_AUTO_CD=1` [help env]. aigrep's chdir-then-exec is harmless.
- Caveats:
  - `--resume <uuid>` with an id that does not exist **creates a new session with that UUID** [cl 0.0.407: "`--resume`
    creates new sessions with provided UUID"]. aigrep should check that the directory exists before offering resume.
  - A session open in another process is "in use". [cl 1.0.110] says a resumed session is marked in use as soon as it
    opens. **Sources are silent** on the marker's exact file name: [rt] has the fragments `inuse.` and `.lock`. Don't
    rely on it.
  - Sessions in a non-default `COPILOT_HOME` need the same `COPILOT_HOME` in the exec environment [help:
    "Continue in the CLI with the same --config-dir or COPILOT_HOME setting"]. Pass it through.

## 5. Read-only safety

- `events.jsonl` and `workspace.yaml` are plain files that the CLI appends to and rewrites. Open them read-only and
  never create sibling files. Handle a partial trailing line and a mid-rewrite YAML by retrying on the next pass.
- `session-store.db`: [rt] shows `PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;` and `wal_checkpoint(TRUNCATE)`.
  Opening a WAL database read-only can still create `-shm`/`-wal` files. If it is used at all, open it with
  `file:…?mode=ro` and, to be fully safe, `immutable=1` or a temp copy (copy `-wal` too). **Recommendation: don't read
  it.** `events.jsonl` has all of its content and more.
- Never open `session.db`; aigrep doesn't need it.

## 6. Support level

**full** is backed by the evidence. The transcript is a documented, versioned, JSON-Schema-described event log with
explicit user, agent, tool, shell-output and file-edit events, plus cwd, branch and model metadata. Resume by id is
documented. Risks: a high churn rate (190 event types, many marked experimental) and an undocumented legacy flat-JSONL
format. Mitigate with lenient parsing and a `version` warning.

## 7. Fixture plan

Commit `crates/ai-adapters/tests/fixtures/cpc/.copilot/session-state/` holding 3 sessions:
1. **Basic:** `session.start` (with `context.cwd/branch`, `selectedModel`), a `user.message`, an `assistant.message`
   with a fenced code block, and `session.shutdown`.
2. **Tools:** a bash `tool.execution_start`/`tool.shell_output`×2/`tool.execution_complete` (with exit code), an edit
   tool with `detailedContent` diff + `fileEdits`, a `session.model_change`, a `checkpoint:true` duplicate record (must
   be skipped), and a truncated last line.
3. **Orphan:** `cwd` set to a non-existent path, unknown `session.start.data.version` (expect a warning).
Each session also needs a `workspace.yaml`.

How to get it: on a scratch account, run `COPILOT_HOME=$(mktemp -d) copilot` in a throwaway repo, have it run `ls`
and edit a file, then copy the session directory. Scrub it with `jq`: drop `transformedContent`, `reasoningOpaque`,
`encryptedContent`, `requestId`/`interactionId`/`*RequestId`, `providerRouting`, and replace home paths with
`/home/user`. Check each line against `session-events.schema.json` (ship that schema's version next to the fixture).
Hand-write variants 2 and 3 from the real one.

## Differences from plan.md / mock

- Path, format, resume and support all **agree**: `~/.copilot/session-state`, `copilot --resume {id}`, full.
- Additions the table lacks:
  - honour `COPILOT_HOME` and pass it through on resume;
  - add Linux fallbacks for legacy XDG stores;
  - a missing id passed to `--resume` silently creates a new session, so gate on the directory existing;
  - the store is one directory per session (`events.jsonl` + `workspace.yaml`), not one file per session.

## What aioptim's rules need

Added 2026-12-24 for ticket 19, from `session-events.schema.json` of 1.0.124, which says what each field holds.
**Not checked on a real session.** What codeburn's
[notes](https://github.com/getagentseal/codeburn/blob/main/docs/providers/copilot.md) say of real sessions is marked [cb].

- **Tokens.** `session.usage_record` has the `usage` of one call: `inputTokens` ("including cache-read and cache-write
  tokens"), `outputTokens`, `cacheReadTokens`, `cacheWriteTokens`, `model` and `apiCallId`, the same as on the
  `assistant.message` that comes after it. Older versions only have `session.shutdown` with
  `modelMetrics.<model>.usage`, the same fields summed. The sums go on after a resume, and start again after a
  compaction in some versions [cb]. A session that was killed has none. `session-store.db` has a row per request [cb];
  aioptim doesn't read it. `outputTokens` on `assistant.message` isn't what was billed.
- **Calls.** Messages with one `apiCallId` are one response.
- **Tools.** `toolRequests[]{toolCallId, name, arguments}` on the message, then `tool.execution_start` and
  `tool.execution_complete{success, result.content, error{message, code}, shellExecution.exitCode, fileEdits[]}`. From
  the CLI's code: `view{path, view_range: [from, to]}` with -1 for the end, `edit{path, old_str, new_str}`,
  `create{path, file_text}`, `bash{command, mode: sync|async}`, `grep`, `glob`, `task`.
- **Exit code.** `shellExecution` is marked experimental. A last line `<exited with exit code N>` is read too; it is
  from memory of the CLI's output, and only half of it could be found in the code.
- **Refused.** `error.code: "denied"` [cb], or `permission.completed` with a `result.kind` that starts with `denied`.
- **The wait for the user** is between `permission.requested` and `permission.completed` with
  `decisionSource: "human_response"`. Its field says that without it, a person must not be assumed.
- **Compaction.** `session.compaction_complete` with `success: true`. `session.context_cleared` and
  `session.truncation` also take messages out of the context.
- **Limits.** `session.error` with `errorType` `quota` or `rate_limit`.
- **Prompts** the user didn't type have a `source` (`skill-…`, `agent-…`), `agentAuthored` or `isAutopilotContinuation`.
- **Subagents** write in the same log, with their `agentId` on each event. `subagent.started` has the `toolCallId` that
  started one, but nothing in the schema says that the two are linked, or how.
- **Add-ons used.** `skill.invoked`, `mcpServerName` on a tool, `agentName` on `subagent.started`.
- **Long logs** move to `events.<n>.jsonl`; the new `events.jsonl` starts with a `session.journal_link` and repeats some
  events with `checkpoint: true`.
