# Harness store: Kilo Code (`kil`)

Answers `.scratch/aigrep/issues/26-harness-store-kilo-code.md`. Researched 2026-12-10.

## Sources (primary, pinned)

- **K** = `Kilo-Org/kilocode` monorepo @ `ab82cc1e44` (2026-12-09). Current VS Code extension, CLI
  (`@kilocode/cli` v7.8.44, bins `kilo` and `kilocode`), JetBrains plugin and Desktop app. The CLI
  engine (`packages/opencode/`, `packages/core/`) is a fork of opencode; Kilo's own edits are marked
  `kilocode_change`.
- **KD** = official docs in that repo, `packages/kilo-docs/pages/` (published at kilo.ai/docs).
- **L** = `Kilo-Org/kilocode-legacy` @ `ae046acafd` (2026-08-03, **archived**). The old
  Cline/Roo-fork extension (`kilocode.kilo-code` v5.x).
- Commit `25d9448d63` in K (2026-08-31), "fix(vscode): remove unsupported legacy migration".
- `xdg-basedir@5.1.0` source (unpkg), the path library K pins.
- Starting point: aikill `agent-path-kilocode.md`. Re-checked here. Where it was right I cite K/L
  directly. One correction is below (the legacy migration no longer exists).

No real Kilo store exists on this machine (checked `~/.local/share/kilo`, `~/.config/Code/...`,
`~/.vscode-server/data/User/globalStorage`). Nothing below was checked against a live store.

## TL;DR

Kilo Code has **two eras**. aigrep needs both of them.

| | Current (rebuild, GA spring 2026, all clients) | Legacy (extension v4/v5, until ~Apr 2026) |
|---|---|---|
| Store | `~/.local/share/kilo/kilo.db` (SQLite, WAL) | `<VS Code user-data>/User/globalStorage/kilocode.kilo-code/tasks/<taskId>/` |
| Format | opencode-style `project`/`session`/`message`/`part` tables (plus Kilo columns and a v2 `session_message` table) | Cline/Roo JSON: `api_conversation_history.json`, `ui_messages.json`, `task_metadata.json` |
| Project path | `session.directory` | only in `taskHistory[].workspace` inside VS Code's `state.vscdb` (not in the task folder) |
| Resume | `kilo --session <id>` (`-s`), run from the session's directory | none: the current extension no longer reads this store |
| Suggested support | **full** | **partial** (read-only fallback, no resume) |

**Differences from `plan.md` / `Main.dc.html`:** the mock store `…/kilocode.kilo-code/tasks` is the
*legacy* store only. The current store is `~/.local/share/kilo/kilo.db`. The current harness *can*
resume (`kilo -s <id>`), so "none: reopen from the task history panel" is wrong for current sessions.
For legacy sessions it is wrong too, because no client reads that panel any more. The evidence supports
**full** for current sessions (same engine and schema family as `opc`), not **experimental**.

## 1. Store locations

### Current era: `kilo.db`

The data root is `path.join(xdgData, "kilo")` (`packages/core/src/global.ts`, `const app = "kilo"`).
`xdg-basedir@5.1.0` does **no OS branching**: it uses `$XDG_DATA_HOME`, else `os.homedir()/.local/share`.
The same fallback rule applies to config, state and cache.

| OS | Default DB path |
|---|---|
| Linux | `~/.local/share/kilo/kilo.db` |
| macOS | `~/.local/share/kilo/kilo.db` (**not** `~/Library/...`) |
| Windows | `%USERPROFILE%\.local\share\kilo\kilo.db` |
| WSL, own CLI | `~/.local/share/kilo/kilo.db` inside the distro |
| WSL, Windows-side store | `/mnt/c/Users/<user>/.local/share/kilo/kilo.db` |

DB file selection (`packages/core/src/database/database.ts`, `path()`):
- `KILO_DB` overrides it. An absolute path is used as is. A relative path resolves under the data root.
  `:memory:` is accepted.
- `XDG_DATA_HOME` moves the whole root.
- **Channel DBs.** On release channels `latest`/`beta`/`prod`, or when `KILO_DISABLE_CHANNEL_DB=1|true`,
  the file is `kilo.db`. Other channels (dev/local builds) use `kilo-<channel>.db`, falling back to an
  existing `opencode-<channel>.db`. The adapter should glob `kilo*.db` (and `opencode-*.db` in the kilo
  root) under the data root.
- The VS Code extension (`kilo-vscode/src/services/cli-backend/server-manager.ts`) and the JetBrains
  plugin (`KiloBackendCliManager.kt`, test `KiloBackendCliManagerEnvTest.kt`) spawn `kilo serve` with
  `KILO_DISABLE_CHANNEL_DB=true`. Kilo Desktop also runs a local `kilo serve` (KD
  `desktop/troubleshooting.md`). So **every client writes to the same `kilo.db`**. There is no
  per-editor `globalStorage` store any more. KD `contributing/architecture/cli-runtime.md`
  ("Persistence") confirms: default `${Global.Path.data}/kilo.db`, `KILO_DB` override, WAL.
- `kilo db path` prints the resolved path, and `kilo db [query]` runs SQL against it
  (`packages/opencode/src/cli/cmd/db.ts`). Useful for diagnostics. aigrep should not depend on it.

Other files under the data root that matter to aigrep:
- `storage/session_diff/<sessionID>.json`: per-session file diffs, still stored as JSON, not in SQLite
  (KD cli-runtime "Some JSON-backed storage remains. Session diffs still use storage path
  `session_diff`"; `packages/opencode/src/storage/storage.ts`).
- `storage/{session,message,part,project}/…/*.json`: the **pre-SQLite** opencode-style JSON layout.
  The CLI migrates it into SQLite once, on first DB creation (KD cli-runtime "Legacy migration";
  `KiloCli.bootstrap` in `packages/opencode/src/index.ts`). Read it only when no DB exists. Treat as
  low priority.
- `snapshot/<project-id>/<worktree-hash>/`: a detached git repo for snapshots/checkpoints (KD
  `code-with-ai/features/checkpoints.md`). It holds the trees that `patch` parts point to.
- **Never read** `auth.json` or the state dir's `daemon.json`. Both hold credentials.

There is **no project-local session store**. Project `.kilo/` / `.kilocode/` folders hold config,
rules and agents only (KD cli-runtime "Global config files…").

### Legacy era: `globalStorage/kilocode.kilo-code`

From L `docs/legacy-ides/getting-started/file-locations.md` and L `src/utils/storage.ts`:

| OS | Base |
|---|---|
| Linux | `~/.config/Code/User/globalStorage/kilocode.kilo-code/` |
| macOS | `~/Library/Application Support/Code/User/globalStorage/kilocode.kilo-code/` |
| Windows | `%APPDATA%\Code\User\globalStorage\kilocode.kilo-code\` |
| WSL → Windows | `/mnt/c/Users/<user>/AppData/Roaming/Code/User/globalStorage/kilocode.kilo-code/` |
| VS Code Remote (WSL/SSH/devcontainer) | `~/.vscode-server/data/User/globalStorage/kilocode.kilo-code/` on the remote side (standard VS Code layout, not stated by Kilo) |

- Variants (Insiders, VSCodium, Cursor, Windsurf…) use their own user-data dir with the same
  `User/globalStorage/kilocode.kilo-code` suffix.
- The setting `kilo-code.customStoragePath` replaces the base (L `storage.ts`, `Package.name` =
  `kilo-code`). It lives in the VS Code `settings.json`. The sources say nothing about how an external
  reader should discover it. aigrep should honour a configured root instead of parsing settings.
- Sessions are in `tasks/<taskId>/` (L `src/shared/globalFileNames.ts`).
- The legacy **JetBrains** plugin used `~/.kilocode/globalStorage/` (L file-locations doc). The docs do
  not say whether it contains `tasks/` with the same layout. That is likely because it ran the same
  extension host, but it is **unverified**.

**Correction to aikill.** The legacy→new migration (`legacy-migration/migration-service.ts`) was
**removed** in K commit `25d9448d63` (changeset: "Stop checking for unsupported legacy Kilo
migrations at startup while keeping Roo Code session import available"). Before it was removed, it read
`globalState["taskHistory"]` and `globalStorageUri/tasks` (at `d83fe7206e`, lines 122–123). The
migration never deleted the old files. So legacy task folders remain on disk, and the current product
**cannot show them at all**. aigrep is the only way to search them.

## 2. Format and schema (current)

SQLite through Drizzle. Table definitions:
`packages/core/src/session/sql.ts`, `project/sql.ts`, `control-plane/workspace.sql.ts`. Migrations:
`packages/core/src/database/migration/*.ts`, named by timestamp (latest seen
`20261122000000_account_server_scoped_key`). Drizzle records applied migrations in
`__drizzle_migrations`. Use the newest applied id as the **schema version marker**, and raise an
adapter warning when it is newer than the last one tested.

Key tables and columns (all times are epoch **ms**):

- `project`: `id`, `worktree` (abs path), `vcs` (e.g. `git`), `name`, `time_created`,
  `time_updated`, `sandboxes` (JSON array). `project_directory(project_id, directory, type
  main|root|git_worktree)`.
- `session`: `id` (`ses_…`), `project_id`, `workspace_id`, `parent_id` (subagent child sessions),
  `slug`, **`directory`** (abs path, may be `''` for very old rows), `path` (subpath relative to
  project), `title`, `version` (Kilo version that created it), `summary_additions/deletions/files`,
  `summary_diffs` (JSON), `metadata` (JSON), `cost`, `tokens_*`, `agent`, **`model`** (JSON
  `{id, providerID, variant?}`), `time_created`, `time_updated`, `time_compacting`,
  `time_archived`.
- `message`: `id` (`msg_…`), `session_id`, `time_created`, `time_updated`, `data` (JSON, opencode
  v1 `Message` minus id/sessionID).
- `part`: `id` (`prt_…`), `message_id`, `session_id`, times, `data` (JSON, v1 `Part` minus ids).
  Order parts by `id`, and messages by `(time_created, id)` (the indexes
  `part_message_id_id_idx` and `message_session_time_created_id_idx`; the CLI reader does the same in
  `packages/opencode/src/session/message-v2.ts` `hydrate`).
- `session_message`: newer v2 event-sourced projection (`type` ∈ user/assistant/shell/system/
  synthetic/compaction/agent-switched/model-switched…, `seq`, `data`). `SessionProjector` writes it
  **alongside** `message`/`part` (`packages/core/src/session/projector.ts`). The shipped CLI still
  reads `message`/`part`. **Recommendation:** parse `message`+`part` (stable, shared with opencode)
  and ignore `session_message` for now. The one exception: `type='shell'` rows (user-typed `!cmd`)
  may only exist there. Check this with the fixture.
- `workspace`: `id`, `type`, `name`, **`branch`**, `directory`, `project_id` (only for worktree/
  remote workspaces).
- Also `todo`, `permission`, `event`, `account`, `credential`, `kilocode_board*`. aigrep must not read
  `account` or `credential`.

`message.data` (schema `packages/schema/src/v1/session.ts`):
- user: `{role:"user", time:{created}, agent, model:{providerID, modelID, variant?}, system?,
  editorContext?:{directory, worktree, activeFile, openTabs, shell…}}`. `editorContext` is a Kilo
  addition.
- assistant: `{role:"assistant", time:{created, completed?}, parentID, modelID, providerID, mode,
  agent, path:{cwd, root}, cost, tokens, error?, finish?}`.

`part.data.type` values: `text`, `reasoning`, `file`, `agent`, `subtask`, `compaction`, `retry`,
`step-start`, `step-finish`, `snapshot`, `patch` (`{hash, files[]}`), and `tool` (`{callID, tool,
state:{status pending|running|completed|error, input, output?, title?, metadata?, time}}`).
- `synthetic: true` / `ignored: true` text parts are injected by the harness. Skip them or demote them.

## 3. Mapping to aigrep's model

| aigrep field | Current source | Legacy source |
|---|---|---|
| session id | `session.id` | task folder name (`taskId`) |
| project path | `session.directory` (else `project.worktree`) | `taskHistory[].workspace` (state.vscdb); fallback: none, so mark as orphan/unknown |
| orphan | `directory` missing on disk, or `''` | same, on `workspace` |
| git branch | **not stored per session**. Only `workspace.branch` for worktree sessions. Sources say nothing else | not stored |
| model | `session.model.id` (+ `providerID`), or per-message `modelID` | `api_req_started` ui message JSON / `apiConfigName` (weak) |
| start/end, duration | `session.time_created` / `time_updated` (ms). Messages give finer bounds | first/last `ts` in `ui_messages.json` (ms) |
| user ▸ | `message.role=user` + `text` parts | api history `role:"user"` text blocks / ui `say:"text"` |
| agent ◇ | assistant `text` parts (`reasoning` optional) | api history `role:"assistant"` text |
| tool ⚙ | `tool` parts (`tool` name, `state.input`, `state.output`) | ui `ask/say:"tool"` (JSON in `text`) |
| shell $ | `tool` parts with `tool:"bash"` (id kept as "bash" for all shells, `tool/shell/id.ts`): `input.command`, `metadata.output`/`state.output`. Also `session_message.type='shell'` | ui `ask:"command"` + `say:"command_output"` |
| diff ± | `tool` `edit`/`write`/`apply_patch` → `state.metadata.diff` (unified diff string; Kilo adds `filediff`); `storage/session_diff/<id>.json`; `patch` parts list files only | ui `tool` messages carrying diffs (Cline/Roo `editedExistingFile`/`appliedDiff` shape, not re-verified here) |
| code ‹› | fenced blocks inside agent text | same |
| files touched | `patch.files[]`, edit/write `input.filePath`, `session.summary_*` | `task_metadata.json` `files_in_context` (Cline/Roo lineage, not re-verified here) |

Subagent sessions have `parent_id` set. Index them, linked to (or folded under) the parent.

## 4. Resume

Current: `kilo --session <id>` (alias `-s`). It also takes an optional positional `[project]` ("path
to start kilo in"). Variants: `--fork` and `--continue`/`-c` (last session in this workspace).
Sources: `packages/opencode/src/cli/cmd/tui.ts` (`$0 [project]` with `continue`, `session`, `fork`);
KD `code-with-ai/platforms/cli-reference.md` lines 125–141; KD `cli.md` "Session Continuation".
`kilo run -s <id> "msg"` continues a session non-interactively.

**aigrep resume command:** `cd <session.directory> && kilo -s <id>`. The binary may also be on PATH as
`kilocode`. Sessions created in VS Code, JetBrains or Desktop live in the same `kilo.db`, so the CLI
can resume them too. The docs never state this cross-client resume outright: it follows from the shared
DB plus the `--session` lookup. Check it with the fixture. Sessions with `time_archived` set may be
hidden from lists. The sources do not say whether `-s` still opens them.

Legacy: **no resume**. The legacy extension is archived. The current extension can no longer import
these tasks (migration removed). The reason to show is "legacy Kilo Code task; no current client can
open it".

## 5. Read-only safety

- `kilo.db` runs in **WAL** mode with `busy_timeout=5000` and `wal_checkpoint(PASSIVE)` at startup
  (`database.ts`). While any Kilo client runs, `kilo.db-wal`/`-shm` exist, and the newest rows may
  only be in the WAL.
- Open with `SQLITE_OPEN_READONLY` (rusqlite `OpenFlags::SQLITE_OPEN_READ_ONLY`) and never run
  pragmas that write. A read-only connection still needs the `-shm` file. If the directory is not
  writable, or the file is on `/mnt/c` (9p/drvfs, where WAL shared memory is unreliable), copy `kilo.db`
  plus `-wal`/`-shm` to a temp dir and open the copy. Opening with `immutable=1` is safe but skips WAL
  contents, so the latest turns go missing.
- Kilo's own preflight (`kilocode/db-preflight.ts`) *chmods* Kilo-owned DB files it finds read-only.
  So do not try to protect the store by changing file modes.
- Legacy JSON files are written whole with `safeWriteJson` (L `task-persistence/*.ts`). Read them
  plainly, and tolerate a partial/invalid JSON parse with an adapter warning. `state.vscdb` is VS Code's
  SQLite (also WAL while VS Code runs). Open it read-only or as a copy, in the same way.

## 6. Support level recommendation

- **Current store: full.** It has a typed, versioned schema, explicit project path, model, timestamps,
  structured tool/shell/diff data, and a real resume flag. It is the same engine and schema family as
  opencode (`opc`, also *full* in plan.md), so the two adapters should share a parser. Kilo adds
  columns (`session.path`, `metadata`, `model`, `agent`, `editorContext`) and different paths and
  DB names. The two schemas are drifting apart, so keep the code shared but tolerant per harness.
  Missing: git branch (same gap as opencode).
- **Legacy store: partial.** Transcripts are readable, but the project path needs `state.vscdb`,
  there is no branch, and there is no resume.
- Overall row in plan.md: `kil | Kilo Code | oss | full | kilo -s <id> (from session dir)`. Also note
  in the Sources detail that legacy `kilocode.kilo-code/tasks` is read as partial.

## 7. Fixture plan

Current (`tests/fixtures/kil/current/`):
1. In a sandbox: `export XDG_DATA_HOME=$tmp/data XDG_CONFIG_HOME=$tmp/cfg XDG_STATE_HOME=$tmp/state`.
2. Running `kilo db path` once creates `kilo.db` with every migration applied. No account is needed.
3. Either (a) run 2–3 short real sessions in a throwaway repo with any provider key (`kilo run -m
   <provider/model> "…"`): one plain Q&A, one that edits a file (diff + patch part), one that runs a
   shell command, one with a subagent `task`. Then `DELETE FROM account; DELETE FROM credential;`,
   remove `auth.json`, grep for keys/home paths, and `VACUUM INTO 'kilo.db'`. Or (b) insert
   hand-written rows into the empty schema for the same cases. (b) is deterministic and secret-free;
   (a) proves the real shape. Do (a) once to model (b).
4. Include: one session whose `directory` does not exist (orphan), one with `directory=''`, one
   `workspace` row with `branch`, one archived session, and a `storage/session_diff/<id>.json`.
5. Also commit a fixture with an uncheckpointed `-wal` to test WAL reads.

Legacy (`tests/fixtures/kil/legacy/`): hand-write `globalStorage/kilocode.kilo-code/tasks/<id>/`
with `api_conversation_history.json` (Anthropic `MessageParam[]` + `ts`), `ui_messages.json`
(`{ts, type:"say"|"ask", say|ask, text}`, covering `text`, `tool`, `command`, `command_output`,
`completion_result`), `task_metadata.json`, plus a tiny `state.vscdb` (`ItemTable(key,value)`,
key `kilocode.kilo-code`, value JSON with `taskHistory:[{id, ts, task, workspace, mode}]`). The
`ItemTable`/extension-id key layout is how VS Code stores `globalState`. Kilo's sources do not
document it.

## Where sources are silent / unverified

- macOS/Windows paths for the current store follow from `xdg-basedir` code, not from Kilo docs
  (KD documents only `~/.local/share/kilo/...` in checkpoints.md). Upstream opencode issue #8235
  (via aikill) says the same.
- Per-session git branch: not recorded (except worktree `workspace.branch`).
- Whether `kilo -s <id>` works from a directory other than the session's own: not documented.
- Whether the legacy JetBrains `~/.kilocode/globalStorage/` holds `tasks/` in the same layout.
- Exact legacy diff payloads in `ui_messages.json` and the `task_metadata.json` shape were not
  re-read here. They come from the Cline/Roo lineage; share findings with the `cln`/`roo` tickets.
- Whether `session_message` will replace `message`/`part` as the only written table: unknown. Watch
  migrations.

## What aioptim's rules need

Added 2026-12-24 for ticket 09, from the source at `078033f` and, for the archived extension,
`ae046ac`. **Not checked on a real session.**

The database:

- It has opencode's version 1 tables, so [opencode's notes](harness-store-opencode.md) hold: tokens,
  forks, exit codes, refusals, times and read ranges. `session_message` is there too, but without
  `session_v2`, and aioptim leaves it alone.
- **Files.** `kilo.db`, `kilo-<channel>.db`, and `opencode-<channel>.db` from before the rename, all in
  `<XDG data>/kilo/`. `KILO_DB` names another one.
- **Imports.** A session made from a Claude Code or Codex one has `session.metadata.migrate`, and its
  copied messages have no tokens. aioptim skips those messages: it reads the original.

The task folders of the archived extension:

- **Tokens.** `ui_messages.json`, `say: "api_req_started"`, whose text is JSON. `tokensIn` counts the
  cached tokens too, unlike Cline's. A failed request has no tokens. Condensing the context is billed
  (`contextCondense.cost`) without its tokens, so those are missing.
- **Model.** Only in the `<model>` of the environment details sent with each user message.
- **Project.** Only in the environment details: `# Current Workspace Directory (…) Files`.
- **Errors.** `is_error`, or a JSON result with `status` `error` or `denied`, or the same as text when
  tools are written as XML. A command's result starts with a line that has `Exit code: N`.
- **Times.** An answer has the time it was saved. A tool has no end, so slow commands aren't found.
- **Read ranges.** `lineRanges` or `line_range` in the input; a cut result says `Showing only N of M
  total lines`. Several files in one read share one result, so aioptim doesn't say which were read.
- **Subtasks.** `parentTaskId` is only in the editor's own database, so a subtask counts as a session.
