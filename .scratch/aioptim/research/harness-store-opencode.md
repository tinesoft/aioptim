# Harness store: opencode (`opc`)

Research for `.scratch/aigrep/issues/19-harness-store-opencode.md`. Vocabulary follows `GLOSSARY.md`.

## Method and sources

- **Primary source: the opencode repo**, `github.com/anomalyco/opencode` (`sst/opencode` now redirects
  there). Cloned at `dev` HEAD `c9b55845` (2026-12-10, release v2.5.1). Four release tags were also
  read: `v1.1.65` (2026-02-13, last JSON-only release), `v1.2.0` (2026-02-14, first SQLite release),
  `v1.19.6` (2026-11-17, last v1.x maintenance line) and `v2.0.0` (2026-09-11).
- **Official docs:** <https://opencode.ai/docs/troubleshooting/> and <https://opencode.ai/docs/cli/>.
- **Related research:** aikill's path notes,
  <https://github.com/tinesoft/aikill/blob/develop/.scratch/aikill/research/agent-path-opencode.md>.
  Their path findings are re-verified below. That doc predates v2, so it covers only the v1 tables.
- **No local store was observed.** opencode is not installed in this sandbox: there is no
  `~/.local/share/opencode`, and `which opencode` finds nothing. Everything here comes from source and
  docs.

## Answer: yes, it moved, twice. There are three store layouts

| Generation | opencode versions | Store | Session data |
|---|---|---|---|
| **L0 JSON** | ≤ v1.1.x (to 2026-02-13) | `<data>/storage/` tree of JSON files | one file per session, message and part |
| **L1 SQLite v1** | v1.2.0 – v1.19.x (2026-02-14 →) | `<data>/opencode.db` | tables `session`, `message`, `part` (+ `project`, `todo`, …) |
| **L2 SQLite v2** | v2.0.0 → current (2026-09-11 →) | same `<data>/opencode.db` | tables `session_v2`, `session_message`, `session_part` (since 2026-10-29) |

Migration behaviour matters for dedup. Each migration **copies the data and never deletes the source**:

- **L0 → L1.** In v1.2.0, `index.ts` runs `JsonMigration.run` once, when `opencode.db` does not exist
  yet. It reads `storage/{project,session,message,part,todo,permission,session_share}/…json` into the
  DB. It deletes nothing, so the old JSON files stay on disk
  (`v1.2.0:packages/opencode/src/index.ts` L82–93; `v1.2.0:packages/opencode/src/storage/json-migration.ts`).
- **L1 → L2.** In v2, `V1Migration` (`packages/core/src/database/v1-migration.bun.ts`) runs in place
  inside the same DB. It copies `session` / `message` / `part` rows into `session_v2` /
  `session_message`, **keeping the same session ids**. It looks for
  `EXISTS (SELECT 1 FROM session_v2 WHERE session_v2.id = session.id)` and
  `hasLegacySessions` checks for the `session` table. Progress is stored in `kv` under the key
  `migration.v1-v2`. The legacy tables are **not dropped**: no migration under
  `packages/core/src/database/migration/` drops `session`, `message` or `part`.
- **`opencode-next.db`.** A database from the earlier v2 "next" channel is imported read-only into the
  main DB (`nextPath()` → `<data>/opencode-next.db`).

**What this means for the adapter.** One machine can hold the same session up to three times, under the
same id: in `session_v2`, in `session`, and in `storage/session/*/<id>.json`. Read the newest
generation present and skip ids already seen there: L2, then L1, then L0. Read L0 only when no
`opencode*.db` exists.

## Store location(s)

The data root is the XDG data home + `opencode`. It comes from `packages/util/src/global-roots.ts`
(current) and `xdg-basedir` (≤ v1.1). It is `XDG_DATA_HOME || ~/.local/share` on **every OS**: there
is no `%APPDATA%` branch.

| OS | Data root (`<data>`) |
|---|---|
| Linux | `~/.local/share/opencode` |
| macOS | `~/.local/share/opencode` (not `~/Library/…`) |
| Windows | `%USERPROFILE%\.local\share\opencode` |
| WSL, Windows-side store | `/mnt/c/Users/<user>/.local/share/opencode` |

Files under `<data>` that aigrep cares about:

- **Main DB (L1/L2): `opencode.db`, with `-wal` and `-shm` sidecars.**
  - **Channel builds** use `opencode-<channel>.db`. Channels `latest`, `dev`, `beta`, `next` and `prod`
    use `opencode.db`; any other channel name gets its own file
    (`packages/cli/src/database-path.ts`; the Rust port has the same logic in
    `packages/cli-rs/crates/cli/src/commands/debug.rs` `database()`).
  - **`OPENCODE_DB` override.** The value is a filename resolved against `<data>`, or an absolute path,
    or `:memory:`. `OPENCODE_DISABLE_CHANNEL_DB=1` forces `opencode.db`.
  - **The docs agree:** "The database normally lives at `~/.local/share/opencode/opencode.db`.
    `OPENCODE_DB` can override the database location." (troubleshooting page).
  - **Discovery glob:** `<data>/opencode*.db`, plus `$OPENCODE_DB` when it is set.
- **Legacy JSON (L0): `storage/`.**
  - `session/<projectID>/<sessionID>.json`
  - `message/<sessionID>/<messageID>.json`
  - `part/<messageID>/<partID>.json`
  - `project/<projectID>.json`
  - `session_diff/<sessionID>.json`
  - `migration`, an integer marker
  - Source: `v1.1.65:packages/opencode/src/storage/storage.ts`.
  - Older layouts under `project/<slug>/storage/session/{info,message,part}` are migrated forward by
    storage migration #0 in the same file.
- **Env overrides:** `XDG_DATA_HOME`, `OPENCODE_DB`, and `OPENCODE_TEST_HOME` (tests only).
- **Project-local stores:** none. A project's `.opencode/` folder holds config (agents, commands and so
  on), not sessions. aikill's notes agree. The docs do not say this directly.
- **Desktop app:** keeps its own `drafts.sqlite` and refuses to share a file with the CLI's
  `opencode.db` (`packages/desktop/src/main/storage/migration.ts`). Sessions are owned by the shared
  background server (CLI docs, "Background service"), which uses the same `<data>`. **Inference:**
  desktop sessions land in the same `opencode.db`. No doc states this.
- **Docs are stale on L0.** The docs' old `project/<slug>/storage/` description is wrong. It is tracked
  as anomalyco/opencode#11560 (see aikill's notes).

## Format and schema

### L2 (current), `packages/core/src/session/sql.ts`

- **`session_v2`**
  - `id` (`ses_…`, descending-sortable), `project_id` → `project.id`, `parent_id` (set means it is a
    subagent's child session), `fork_session_id`.
  - `slug`, `directory` (absolute; on Windows stored with `/`, as in `C:/Users/…`, per
    `database/path.ts`; may be `''` on legacy rows), `path`.
  - `title`, `version` (the opencode version string), `model` (JSON `{id, providerID, variant?}`),
    `agent`.
  - `summary_additions`, `summary_deletions`, `summary_files`, `summary_diffs` (JSON), `cost`,
    `tokens_*`.
  - `time_created`, `time_updated`, `time_busy`, `time_idle`, `time_archived`, … All are **epoch
    milliseconds**.
- **`session_message`**
  - `id` (`msg_…`), `session_id`, `type`, `seq` (order; unique per session), `time_created`,
    `time_updated`, `data` (JSON).
  - `type` is one of: `user`, `assistant`, `shell`, `synthetic`, `system`, `skill`, `compaction`,
    `idle`, `agent-switched`, `model-switched`, `location-switched`
    (`packages/schema/src/session-message.ts` `Info`).
- **`session_part`**
  - Columns: `message_id`, `session_id`, `ordinal`, `type` (`text` | `reasoning` | `tool`), `call_id`,
    `data` (JSON).
  - Assistant content was moved out of `data.content` into this table on 2026-10-29
    (migration `20261029002625_session_part`).
  - **Readers must merge them:** parts in `ordinal` order, then any inline `data.content`. This is what
    `withParts` does in `session/history.ts`. Older rows keep inline content only.
- **`project`**: `id`, `worktree` (absolute path), `vcs`, `name`, ….
- **Media.** Pasted media lives in `blob_v2` / `blob_ref_v2`, with legacy `blob` / `blob_ref`. User
  messages refer to it as `media:<hash>`. Skip it.

### L1 (v1.2 – v1.19), migration `20260127222353_familiar_lady_ursula`

- `session(id, project_id, parent_id, slug, directory, title, version, summary_*, time_created,
  time_updated, time_archived, …)`.
- `message(id, session_id, time_created, time_updated, data)` and
  `part(id, message_id, session_id, time_created, time_updated, data)`.
- `data` is the v1 `MessageV2` JSON minus ids:
  - A message has `role` `user` | `assistant`.
  - An assistant message also has `modelID`, `providerID`, `path.{cwd,root}`, `time.{created,completed}`,
    `cost` and `tokens`.
  - A part has `type` `text` | `reasoning` | `tool` | `file` | `patch` | `step-start` | `step-finish` |
    `snapshot` | `agent` | `subtask` | `retry` | `compaction`.
  - Source: `v1.1.65:packages/opencode/src/session/message-v2.ts`.

### L0 (≤ v1.1)

- The same v1 `Session.Info`, `MessageV2.Info` and `MessageV2.Part` JSON, one object per file, ids
  included.
- Session JSON has `id`, `projectID`, `directory`, `parentID?`, `title`, `version`,
  `time.{created,updated,archived?}` and `summary` (`v1.1.65:packages/opencode/src/session/index.ts`).

### Schema version markers

- **L2/L1:** the table `migration(id, time_completed)`, which has one row per applied migration id,
  such as `20261209191917_session_media_blobs`. Older DBs have `__drizzle_migrations` instead.
- **Table presence tells L1 from L2:** `session_v2` versus `session`.
- **Per session:** `version` (the writer's opencode version).
- **L0:** the `storage/migration` integer.
- **Churn is high:** 76 DB migrations between 2026-01 and 2026-12. When a table or column is unknown,
  parse defensively and raise an adapter warning; do not fail.

## Fields aigrep needs

| aigrep field | L2 source | L1 / L0 source |
|---|---|---|
| `id` | `session_v2.id` | `session.id` / file stem |
| `project` | `session_v2.directory` (fallback `project.worktree`); turn `/` back into `\` on Windows | `session.directory` / `directory` |
| `project_exists` (orphan) | `!exists(directory)`; treat empty `directory` as orphan | same |
| `branch` | **not stored.** The sources have no branch field (no `branch` in `schema/src/session*.ts`, `project.ts` or `worktree/sql.ts`). Use `None`. Do not run git live in the adapter. | not stored |
| `model` | `session_v2.model.id` (+ `providerID`); per message `assistant.data.model` | `assistant.modelID` / `providerID` (the user message also has `model`) |
| `started` | `time_created` (ms) | `time.created` |
| `duration` | `time_updated − time_created`, or the last message's `time_updated` | same |
| `source_path` | the `.db` path (several sessions per file); key incremental reindex on `(mtime, size)` of the `.db` **and** the `-wal` file | `.db`, or the session JSON |

Child sessions (`parent_id`, created by subagents) exist in every layout. **Recommendation:** index them
as their own sessions but link or hide them under the parent. The plan does not cover this.

### Mapping messages to Role

| opencode source | L2 | L1/L0 | aigrep Role |
|---|---|---|---|
| user prompt | `type=user`: `data.text` (+ `files`) | `role=user`, `text` parts not `synthetic`/`ignored` | **User** |
| agent reply | `assistant`, part `text` | `assistant`, part `text` | **Agent** |
| agent reasoning | part `reasoning` | part `reasoning` | Agent (collapsed) or skip |
| shell tool | part `tool`, `name="shell"`: `state.input.command`; output in `state.content[]` text / `metadata` | `tool="bash"`: `state.input.command`, `state.output`, `state.metadata.output` | **Shell** |
| user `!cmd` | `type=shell`: `command`, `output.output`, `exit` | not modelled separately in v1 | **Shell** |
| edits | `tool` `edit`/`write`/`patch`: `state.metadata.files[] = {file, patch}` (unified diff) | `edit`/`write`/`multiedit`/`apply_patch`: `state.metadata.diff`; `patch` part has `files[]` | **Diff** |
| other tools | `read`, `grep`, `glob`, `webfetch`, `subagent`, MCP tools… | `read`, `grep`, `task`… | **Tool** |
| code blocks | none as such; take fenced blocks from text | same | **Code** (aigrep-side) |
| `files_touched` | tool `state.input.path` (`read`/`edit`/`write`), `metadata.files[].file` | `state.input.filePath`, `patch.files` | from tool parts |
| `synthetic`, `system`, `skill`, `compaction`, `idle`, `*-switched` | – | `step-*`, `snapshot`, `retry`, `compaction` | skip; maybe Tool (faint) |

Message timestamps come from `session_message.time_created` (L2), or `time.created` in the message data
(L1/L0).

**Unverified, because the sources are silent on the persisted shape.** The exact JSON of
`state.content[]` and the per-tool `metadata` keys in L2 are not fully pinned down. The
`tool/plugin/shell.ts`, `edit.ts` and `patch.ts` metadata was skimmed, not traced end to end. Confirm
against the fixture.

## Resume

- **Command:** `opencode --session {id}` (alias `-s {id}`), run from the project folder.
- **Confirmed in source** for v1 and v2:
  - v1: `v1.1.65:packages/opencode/src/cli/cmd/tui/thread.ts`, option `session`, alias `s`,
    "session id to continue".
  - v2: `packages/cli/src/commands/commands.ts`, root flag `session`, alias `s`.
- **Related flags:** `--continue`/`-c` reopens the last session. `--fork` exists in v1.
- **v2 caveat:** the v2 flag is described as "Session ID to continue, **or to create if it does not
  exist**" (`commands/handlers/default.ts`). A stale id silently opens a new, empty session instead of
  failing. aigrep should resume only ids it has just read from the store.
- **The CLI docs page does not list `--session`.** On this point the docs are silent and the source is
  the authority.
- **`plan.md` entry:** "verify" → **confirmed** as `opencode --session {id}`. This matches the mock
  (`Main.dc.html` `res:'opencode --session {id}'`).

## Read-only safety

- **The DB is held open with WAL, continuously.** Both L1 and L2 open the DB with
  `PRAGMA journal_mode = WAL` and `busy_timeout = 5000`
  (`packages/core/src/database/database.ts` L42–46; `v1.2.0:…/storage/db.ts`).
- **The holder is the shared background server, not just the TUI.** Since v2, that server "owns
  sessions" (CLI docs), so the DB can be open even when no TUI is running.
- **Do not use `immutable=1` on a live DB.** `plan.md` allows `?mode=ro&immutable=1`. But with WAL,
  recent messages sit in `-wal` until a checkpoint. `immutable=1` ignores the WAL, so it misses them,
  and SQLite documents that it can return wrong results or `SQLITE_CORRUPT` if the file changes
  (<https://www.sqlite.org/uri.html>, "immutable").
- **Recommended way to read:**
  1. Preferred: copy `opencode.db`, `opencode.db-wal` and `opencode.db-shm` together into a temp dir,
     and open the copy.
  2. Alternative: `?mode=ro` without `immutable`. A read-only connection never writes the main DB.
     WAL readers do need `-shm` (<https://www.sqlite.org/wal.html#readonly>).
- **WSL (`/mnt/c`):** SQLite locking over drvfs is unreliable, so always copy.
- **L0 JSON:** opencode's locks were in-process only (`v1.1.65:packages/opencode/src/util/lock.ts`), so
  plain reads are safe.
- **Never touch the DB's migration state.** Opening a DB with opencode's code would run its migrations;
  aigrep uses its own `rusqlite` reader, so that cannot happen.

## Support level

**Recommend: keep `full` for L2 and L1 (SQLite), and treat L0 JSON as best-effort.** Within `full`:

- **Supported by the evidence:** stable ids, the project directory, model, timestamps, every role
  except Code (which aigrep derives itself), a resume command, and one schema per layout with a clear
  version marker.
- **Missing:** branch, which opencode does not store. This is a field gap, not a support-level issue.
- **Main risk:** schema churn (three layouts in 10 months, 76 migrations), so the adapter needs a
  layout probe and warnings.

## Fixture plan

opencode is not installed here, so no real sample was captured. Plan:

1. **L2 and L1 SQL fixtures.** Write SQL text dumps (`fixtures/opc/v2.sql` and `v1.sql`) using the
   `CREATE TABLE` statements from the migrations cited above. Each holds two or three sessions with
   fake paths under `/home/user/proj`:
   - one session covering user, agent text, a `shell` tool, an `edit` tool with a
     `metadata.files[].patch`, a `read` tool, a fenced code block, and a `type=shell` user command;
   - one child session (`parent_id` set);
   - one orphan (a directory that does not exist).

   The test setup builds a `.db` from each dump. Commit text, not binaries.
   - **v2 dump:** include one `session_part`-split assistant message and one with inline content.
   - **v1 dump:** include the legacy `session` tables, with one session also present in `session_v2`
     to test dedup.
2. **L0 JSON fixture.** A small hand-written `storage/` tree: one session, three messages, a few parts.
3. **Real-shape check.** Run the real tool once against the hand-written fixtures:
   - `XDG_DATA_HOME=$(mktemp -d) opencode --standalone` in a scratch repo, with a cheap model;
   - export each session with `opencode session export <id> --sanitize`. v2 has a built-in redaction
     flag (`commands.ts`, "Redact sensitive transcript and file data"); in v1 the command is
     `opencode export`.
   - Compare the exported shape against the fixtures, then delete the temp dir.

## Differences from `plan.md` and the mock

- **Store path.** The mock says `~/.local/share/opencode/storage`. That is the **legacy L0** location
  only. Current stores are `~/.local/share/opencode/opencode.db` (SQLite, WAL), or
  `opencode-<channel>.db`, or `$OPENCODE_DB`. Windows uses `%USERPROFILE%\.local\share\opencode`, not
  `%APPDATA%`.
- **Format.** The mock implies JSON files. In fact it is SQLite since v1.2.0, with two SQLite schemas,
  v1 tables and v2 tables, in the same file.
- **Read-only.** `plan.md` offers `?mode=ro&immutable=1`. For opencode's live WAL DB, use copy-to-temp
  (with `-wal` and `-shm`) or `mode=ro` without `immutable`.
- **Resume.** Matches the mock: `opencode --session {id}`. One caveat: v2 creates a new session when the
  id is unknown.
- **Branch.** The mock shows `perf/bulk-stream`; opencode does not store a branch.
- **Support level.** `full` is confirmed. No change.

## What aioptim's rules need

Added 2026-12-24 for ticket 02, from the source at `09ff3e1` (v2) and `v1.19.6`. Checked on real
sessions of 2.6.7 on 2026-12-26 (see ticket 02): tokens, cache, errors, refusals, times and line ranges
all matched. Pruning was not present in those sessions.

- **Tokens.** On each assistant message: `tokens{input, output, reasoning, cache{read, write}}`.
  Nothing overlaps: `input` leaves out the cache, and `output` leaves out the reasoning, which is
  billed as output. In v2 a `compaction` message has its own.
- **Forks and upgrades** give a message a new id but keep its time and tokens, so aioptim knows a
  response by those.
- **Exit code.** A command that failed still has the status `completed`; look at
  `state.metadata.exit`.
- **Refusals.** v2 has `state.error.type` (`permission.rejected`, `aborted`, `tool.interrupted`). v1
  only has the message text.
- **Times.** v1: `state.time{start, end}`. v2: `time{created, ran, completed}` on the part, where
  `ran` comes after any wait for permission.
- **Read ranges.** v1: `metadata.display{lineStart, lineEnd, totalLines}`. Otherwise `offset` (from 1)
  and `limit` in the input; a cut output says where to go on.
- **MCP tools** aren't marked, so they count as other tools.
- **Pruning.** opencode can drop old tool results from the context (`time.compacted` in v1). Reading
  the file again is then legitimate, so the adapter passes the time on as `ToolCall::pruned`. Whether
  v2 records it is not checked yet.
