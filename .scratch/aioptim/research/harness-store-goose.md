# Harness store: goose (`gse`)

Research for `.scratch/aigrep/issues/27-harness-store-goose.md`.

**Method.** I read the goose source code at `aaif-goose/goose` `main`, commit
`1e8021b9d08d997240476e260dbf1ffa71e63626` (2026-12-09, workspace version `1.63.0`), its in-repo docs
(`documentation/docs/guides/**`), and the `etcetera 0.11.0` crate it uses to resolve paths. Goose is
**not installed** in this sandbox (`~/.local/share/goose` and `~/.config/goose` are absent, and there is
no `/mnt/c`), so I saw no real store; everything below comes from the docs and source code.
aikill's path note ([agent-path-goose.md][aikill]) was re-checked against the same source and agrees
on paths. This note adds the schema, how to parse it, resume, and read-only safety.

Repo move: `block/goose` now redirects to `aaif-goose/goose` (the AAIF donation, see aikill note).
The on-disk names (`Block`, `goose`) did not change. Path code keeps `"Block"` on purpose
"for backwards compatibility" ([paths.rs][paths]).

Short source names used below:

- `SM` = `crates/goose/src/session/session_manager.rs`
- `LEG` = `crates/goose/src/session/legacy.rs`
- `MSG` = `crates/oi-kit-provider-types/src/conversation/message.rs`
- `CLI` = `crates/goose-cli/src/cli.rs`
- `BLD` = `crates/goose-cli/src/session/builder.rs`
- `DEV` = `crates/goose/src/agents/platform_extensions/developer/`

## 1. Store location

All goose dirs come from `Paths::data_dir()` ([paths.rs][paths]). The session store is
`<data_dir>/sessions/sessions.db` (`SM`: `SESSIONS_FOLDER = "sessions"`, `DB_NAME = "sessions.db"`,
`SessionStorage::new(Paths::data_dir())`).

| Platform | Default store | Source |
|---|---|---|
| Linux | `$XDG_DATA_HOME/goose/sessions/sessions.db`, which falls back to `~/.local/share/goose/sessions/sessions.db` | `etcetera` `choose_app_strategy` → `Xdg` on non-Windows; `base_strategy/xdg.rs`: `XDG_DATA_HOME` (used only if absolute) else `.local/share/` |
| macOS | **Same XDG path** `~/.local/share/goose/sessions/sessions.db`, **not** `~/Library/Application Support` | `etcetera/src/app_strategy.rs`: `#[cfg(target_os="macos")] create_strategies!(Apple, Xdg)`, so `choose_app_strategy` = `Xdg`; docs `guides/logs.md` "Unix-like" row |
| Windows | `%APPDATA%\Block\goose\data\sessions\sessions.db` (falls back to `%USERPROFILE%\AppData\Roaming\…`) | `etcetera` `app_strategy/windows.rs`: `<RoamingAppData>\<author>\<app_name>\data`; docs `guides/logs.md` table |
| WSL (Linux goose) | as Linux, inside the distro | as above |
| WSL (Windows goose seen from WSL) | `/mnt/c/Users/<user>/AppData/Roaming/Block/goose/data/sessions/sessions.db` | follows from the Windows row. **The sources say nothing about WSL.** |
| Override (any OS) | `$GOOSE_PATH_ROOT/data/sessions/sessions.db` (ignored unless the value is an absolute path) | `paths.rs` `get_dir` / `validated_path_root`; docs `guides/environment-variables.md` |

- **Desktop and CLI share one store.** The docs say: "Sessions created in goose Desktop can be resumed in the CLI and
  vice versa. All sessions are stored in the same database" (`guides/sessions/session-management.md`).
  `guides/logs.md` says the Desktop app's own `main.log` is "operational logs", not conversations.
- **No project-local session store.** The project-local `.goose/` folder holds only recipes and skills (aikill note §2).
  `SM` always roots the DB at `Paths::data_dir()`.
- **Legacy JSONL files (before v1.10.0)** are at `<data_dir>/sessions/*.jsonl`, in the same folder as the DB.
  Docs: "Legacy `.jsonl` files remain on disk but are no longer managed by goose"
  (`guides/logs.md`, `session-management.md`). `SM::import_legacy` runs **only when the DB is first
  created**. It reads every `*.jsonl` in that folder into the DB and **does not delete them**. If both
  exist, the same session is in both places under the same id.
- The store folder is created with mode `0700` on Unix (`SM::create_pool`).
- Sources are silent on any older location (before JSONL, e.g. under `~/.config/goose/sessions`). I did not
  verify one, so aigrep should not glob for it.

Suggested `store_globs`: `{data}/goose/sessions/sessions.db`, `{data}/goose/sessions/*.jsonl`
(Unix). On Windows the same two under `%APPDATA%\Block\goose\data\sessions\`. Also check
`$GOOSE_PATH_ROOT/data/sessions/` when that variable is set.

## 2. Format and schema

**SQLite in WAL mode**, opened through `sqlx` (`SM::create_pool`: `journal_mode(Wal)`, `busy_timeout(30s)`,
`foreign_keys(true)`, `create_if_missing(true)`).

**Schema version marker.** Table `schema_version(version INTEGER PRIMARY KEY, applied_at TIMESTAMP)`.
The current version is `CURRENT_SCHEMA_VERSION = 18` (`SM`). The version is `SELECT MAX(version) FROM schema_version`.
Migrations 1–18 in `SM::apply_migration` only `ALTER TABLE … ADD COLUMN` or create tables, so
**columns are added and never removed**. Most columns aigrep needs (`working_dir`, `created_at`, …)
exist from v1. `name`/`user_set_name` were added in v4, `session_type` in v5,
`provider_name`/`model_config_json` in v6, `messages.message_id` in v7, `archived_at`/`project_id`
in v12, and `parent_session_id` in v15. The adapter should check `pragma_table_info` and add a Sources
warning when the version is > 18.

**Tables aigrep uses** (fresh-schema DDL, `SM::create_schema`):

```sql
sessions(id TEXT PK, name TEXT, description TEXT, user_set_name BOOL,
         session_type TEXT DEFAULT 'user', working_dir TEXT NOT NULL,
         created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP, updated_at TIMESTAMP …,
         extension_data TEXT, *_tokens INTEGER…, accumulated_cost REAL,
         schedule_id, recipe_json, user_recipe_values_json,
         provider_name TEXT, model_config_json TEXT, goose_mode TEXT,
         archived_at TIMESTAMP, project_id TEXT, parent_session_id TEXT,
         system_prompt_override, system_prompt_extras_json, container_id)
messages(id INTEGER PK AUTOINCREMENT, message_id TEXT, session_id TEXT → sessions(id),
         role TEXT NOT NULL, content_json TEXT NOT NULL,
         created_timestamp INTEGER NOT NULL, timestamp TIMESTAMP, tokens INTEGER, metadata_json TEXT)
```

Other tables: `usage_ledger` (per-call `model`, tokens and cost), `session_tags`, provider-inventory tables,
and, only in DBs migrated through v10, `threads`/`thread_messages` plus `sessions.thread_id`.
A fresh v18 DB has none of the v10 thread objects, and no current code reads them (grep finds no
`FROM threads`). aigrep should ignore them.

**How one session maps to rows.** One row in `sessions` and N rows in `messages` with that `session_id`.
Goose reads them with `ORDER BY created_timestamp, id` (`SM::get_conversation`). `created_timestamp` is
in seconds, so the autoincrement `id` breaks ties. aigrep must use the same order.

**`session_type`** (`SM` `enum SessionType`, snake_case): `user`, `scheduled`, `sub_agent`, `hidden`,
`terminal`, `gateway`, `acp`. Goose's own list and resume code uses `user` + `scheduled`
(`SM` `list_sessions`, `CLI::get_or_create_session_id`). Recommendation: index `user`, `scheduled`,
`terminal`, `acp` and `gateway`. Index `sub_agent` too, but tie it to its parent through `parent_session_id`. Skip `hidden`.

**Message JSON.** `messages.role` is `"user"` or `"assistant"`. Goose skips any other value (`SM::get_conversation`).
`content_json` is a JSON array of `MessageContentBlock` (`MSG`, `#[serde(tag="type", rename_all="camelCase")]`):

| `type` | Shape (key fields) | aigrep `Role` |
|---|---|---|
| `text` | `{text}` | `User` if row role is user, else `Agent`. Fenced blocks inside → `Code` |
| `toolRequest` | `{id, toolCall:{status:"success", value:{name, arguments}} \| {status:"error", error}}` | depends on tool name (below) |
| `toolResponse` | `{id, toolResult:{status, value:{content:[{type:"text",text}…], isError?}}}` | output of the matching request (`id`) |
| `thinking` / `redactedThinking` | `{thinking, signature}` | skip, or `Agent` with a dim style |
| `image`, `document` | binary or attachment | skip (placeholder text) |
| `toolConfirmationRequest`, `actionRequired`, `systemNotification`, `error` | | `Tool` (dim) or skip |

Sources: `MSG` (`ToolRequest`, `ToolResponse`), `conversation/tool_result_serde.rs` (the
`status`/`value`/`error` envelope). Tool requests sit in **assistant** rows. Their responses sit in the
following **user** row. A user row that holds only `toolResponse` blocks is not a user prompt.

`metadata_json` (`MSG` `MessageMetadata`, camelCase): `userVisible`, `agentVisible`, and an optional
`inference:{provider, requestedModel, resolvedModel?, providerSessionId?}`. Rows with
`userVisible:false` hold compaction summaries and agent-only context. aigrep should hide them or mark them as `Tool`.

**Tool names** are `<extension>__<tool>` (`tool_snapshot.rs`, `extension_manager/tests.rs`:
`developer__shell`). They differ by version:

- **Current** built-in developer extension (`DEV/mod.rs`): `shell {command, timeout_secs?}` → `Shell`;
  `write {path, content}` → `Code` + files touched; `edit {path, before, after}` → `Diff` (build
  `-before` / `+after` lines) + files touched; `tree`, `read_image` → `Tool`.
- **Older (e.g. v1.10.0, `crates/goose-mcp/src/developer/rmcp_developer.rs`)**: `text_editor {command:
  view|write|str_replace|insert|undo_edit, path, file_text?, old_str?, new_str?, diff?}`, and `shell {command}`.
- Any other tool (MCP extensions) → `Tool`.

**Legacy JSONL** (`LEG::load_session`). The filename stem is the session id (old format
`YYYYMMDD_HHMMSS`). Line 1 is a session metadata object (`description`, `working_dir`, which may be
missing or `""`, `created_at`, …). Every later line is one `Message` JSON object
`{id, role, created, content:[…same blocks…], metadata?}`. Goose skips lines it cannot parse and files over
50 MiB or empty.

## 3. Fields aigrep needs

| aigrep field | goose source |
|---|---|
| `Session.id` | `sessions.id`, `YYYYMMDD_<N>` with the date in **UTC** (`SM::create_session`: `Utc::now().format("%Y%m%d")`). Docs: `guides/logs.md`. Legacy JSONL: the file stem |
| `project` | `sessions.working_dir` (absolute path, written from `std::env::current_dir()`). Legacy: metadata `working_dir`, possibly `""` |
| orphan | `!Path::new(working_dir).exists()`. Treat an empty `working_dir` (legacy) as unknown project/orphan. On WSL, translate a Windows-store path `C:\…` → `/mnt/c/…` before checking (inference, no source) |
| `branch` | **Not stored.** No branch column or field in `sessions`, `messages` or `extension_data`. Leave it `None` |
| `model` | `json_extract(model_config_json,'$.model_name')` (`ModelConfig.model_name`, `oi-kit-provider-types/src/model.rs`) and `provider_name`. Per message: `metadata_json.inference.resolvedModel` ?? `requestedModel`. Otherwise `usage_ledger.model` |
| `started` | `sessions.created_at`. SQLite `CURRENT_TIMESTAMP` text `YYYY-MM-DD HH:MM:SS`, in **UTC** with no zone marker |
| `duration` | `MAX(messages.created_timestamp)` − `created_at`. `updated_at` is also bumped by metadata edits (`SM`: `updated_at = datetime('now')`), so prefer the messages |
| title (extra) | `name` (auto-generated or user-set), falling back to `description` |
| `Message.ts` | `messages.created_timestamp` (Unix seconds) |
| `role`, `text`, `code`, `diff_lines`, `shell_output`, `files_touched` | from the content blocks and tool names, §2 |

## 4. Resume

**Verified command** (`CLI` `Command::Session`, flags `--resume/-r` and `Identifier.session_id`
with `long = "session-id", alias = "id"`; docs `guides/goose-cli-commands.md` lines "goose session
--resume --session-id 20251108_2"):

```
goose session --resume --session-id {id}
```

- `--id` is a hidden clap alias, so `goose session --resume --id {id}` also works. Prefer the documented
  `--session-id`. Short form: `goose s -r --session-id {id}` (`visible_alias = "s"`).
- **The mock's `goose session resume --id {id}` is wrong.** `SessionCommand` has no `resume`
  subcommand (its variants are `List`, `Remove`, `Export`, `Import`, `Diagnostics`, `Rename`). "resume" is a flag on `goose session`.
- Working dir: when resuming, `BLD` compares the current dir with `session.working_dir`. In interactive mode it **asks
  whether to `cd`** to the original folder (it warns if that folder no longer exists). Non-interactive runs
  stay put and warn. aigrep should run the command **from the project dir** so goose does not prompt. If the project is an orphan, goose still
  resumes but warns.
- Legacy JSONL sessions: `goose session --resume --path <file.jsonl>` is documented ("legacy session
  storage"). The CLI takes the id from the file stem and looks it up in the DB, so it works only
  if the file was imported.
- `scheduled`/`sub_agent`/`hidden` sessions can be resumed by explicit id (the lookup does not filter by type).
  The sources do not say whether doing so is useful.

## 5. Read-only safety

- Goose holds the DB open in **WAL** mode, as a pool, for the whole time the process runs, and writes inside `BEGIN IMMEDIATE`
  transactions. The Desktop app (`goosed`) and every CLI process share the same file. WAL lets readers run
  alongside one writer, so reading never blocks goose and goose never blocks a reader for long.
- **Never open the store through goose or its library.** `SessionStorage::pool()` runs migrations,
  `create_schema` and `import_legacy` on first touch. These are writes. The same applies to `goose session list/export`.
- aigrep should open it with `rusqlite` `OpenFlags::SQLITE_OPEN_READ_ONLY` (URI `file:…?mode=ro`), set a
  `busy_timeout`, and never issue PRAGMAs that write (`journal_mode`, `wal_checkpoint`) or `VACUUM`.
  A read-only connection still needs the `-shm` file to exist or be creatable to read a WAL DB. The store folder
  belongs to the same user (`0700`), so this works. See [SQLite WAL, "Read-only databases"][walro].
- **WSL reading a Windows store** over `/mnt/c` (drvfs/9p): SQLite WAL shared memory does not work
  across the Windows/Linux boundary, so a live read can fail or show stale data. Copy
  `sessions.db` + `sessions.db-wal` to a temp folder and read the copy. This is an inference; the goose sources say nothing about it.
- Legacy JSONL files are plain files that goose no longer writes, so reading them is always safe.

## 6. Support level

`plan.md` says **experimental**. The evidence supports **partial**, and **full** once fixtures pass:

- For: a single documented store whose location is the same on every OS. The schema has an explicit version marker and only adds
  columns. The docs themselves show `sqlite3` queries on `sessions`/`working_dir`. Messages are structured
  JSON with typed tool calls, so `Shell`, `Diff` and `Code` can be told apart reliably. Resume is first-class and works by id.
- Against: no git branch. Tool names and argument shapes changed between versions (`text_editor` → `write`/`edit`).
  The schema changes often (18 migrations, v1.63). Two formats (DB + legacy JSONL) hold duplicate ids. WAL makes reads from WSL fragile.

Recommend **partial** (`◐`). Promote to full once the fixture below and a JSONL fixture pass.

## 7. Fixture plan

No real store is available here. Two options:

1. **Hand-built DB (preferred, no secrets).** A script `fixtures/goose/build.sql` that runs the v18
   DDL from `SM::create_schema` (+ `INSERT INTO schema_version VALUES (18, …)`) and inserts 3 sessions:
   - `20260101_1`, `user`, `working_dir` = a path that exists in the test tmpdir, `model_config_json`
     `{"model_name":"claude-sonnet-4"}`. Rows: user text with a code fence; assistant text +
     `toolRequest` `developer__shell {command:"ls"}`; user `toolResponse` with output text; assistant
     `toolRequest` `developer__edit {path,before,after}`; `developer__write {path,content}`;
     a `thinking` block; one row with `metadata_json` `userVisible:false`.
   - `20260101_2`, `user`, `working_dir` = `/nonexistent/project` (orphan), old-style
     `developer__text_editor` `str_replace` call.
   - `20260101_3`, `sub_agent`, `parent_session_id = 20260101_1`.
   Also add one legacy `20250325_200615.jsonl` (metadata line + 3 messages, like the `LEG` test fixture),
   and one `schema_version` = 19 copy to exercise the unknown-version warning.
2. **Validate the fixture against goose itself** (once, by hand, not in CI). Copy it to
   `$GOOSE_PATH_ROOT/data/sessions/sessions.db` with a throwaway absolute `GOOSE_PATH_ROOT`, then run
   `goose session list --format json` and `goose session export --session-id 20260101_1 --format json`.
   Goose writes to that copy (migrations), never to the committed file. A real-capture alternative:
   run a short goose session against a local Ollama model with `GOOSE_PATH_ROOT` set, then scrub the content.

## Differences from `plan.md` / the mock (`Main.dc.html`)

| Item | Mock / plan | Verified |
|---|---|---|
| Store | `~/.local/share/goose/sessions` | Correct folder on Linux **and macOS**. The actual store is the file `sessions.db` (SQLite, WAL) in it, plus legacy `*.jsonl`. Windows: `%APPDATA%\Block\goose\data\sessions\sessions.db`. `GOOSE_PATH_ROOT` and `XDG_DATA_HOME` override it |
| Resume | `goose session resume --id {id}` | **Wrong.** `goose session --resume --session-id {id}` (`--id` is an accepted alias). There is no `resume` subcommand |
| Support | experimental | Evidence supports **partial** |
| Branch | `Session.branch` | Goose does not record it. Always `None` |

## Sources

- [paths]: https://github.com/aaif-goose/goose/blob/1e8021b9d08d997240476e260dbf1ffa71e63626/crates/goose/src/config/paths.rs
- `SM`: https://github.com/aaif-goose/goose/blob/1e8021b9d08d997240476e260dbf1ffa71e63626/crates/goose/src/session/session_manager.rs (schema `create_schema`, migrations `apply_migration`, `create_session`, `get_conversation`, `import_legacy`, `create_pool`)
- `LEG`: https://github.com/aaif-goose/goose/blob/1e8021b9d08d997240476e260dbf1ffa71e63626/crates/goose/src/session/legacy.rs
- `MSG`: https://github.com/aaif-goose/goose/blob/1e8021b9d08d997240476e260dbf1ffa71e63626/crates/oi-kit-provider-types/src/conversation/message.rs and `tool_result_serde.rs`, `model.rs` next to it
- `CLI`: https://github.com/aaif-goose/goose/blob/1e8021b9d08d997240476e260dbf1ffa71e63626/crates/goose-cli/src/cli.rs ; `BLD`: `crates/goose-cli/src/session/builder.rs`
- `DEV`: https://github.com/aaif-goose/goose/tree/1e8021b9d08d997240476e260dbf1ffa71e63626/crates/goose/src/agents/platform_extensions/developer
- Older tool shapes: https://github.com/aaif-goose/goose/blob/v1.10.0/crates/goose-mcp/src/developer/rmcp_developer.rs
- Docs: `documentation/docs/guides/logs.md`, `guides/sessions/session-management.md`, `guides/goose-cli-commands.md`, `guides/environment-variables.md` (same commit)
- `etcetera 0.11.0` (crates.io source): `src/app_strategy.rs`, `src/app_strategy/{xdg,windows}.rs`, `src/base_strategy/{xdg,windows}.rs`
- [walro]: https://www.sqlite.org/wal.html#readonly
- [aikill]: https://github.com/tinesoft/aikill/blob/develop/.scratch/aikill/research/agent-path-goose.md

[paths]: https://github.com/aaif-goose/goose/blob/1e8021b9d08d997240476e260dbf1ffa71e63626/crates/goose/src/config/paths.rs
[walro]: https://www.sqlite.org/wal.html#readonly
[aikill]: https://github.com/tinesoft/aikill/blob/develop/.scratch/aikill/research/agent-path-goose.md

## What aioptim's rules need

Added 2026-12-24 for ticket 11, from the source at `bdaead1`. **Not checked on a real session.**

- **Tokens.** One `usage_ledger` row for each call, since schema version 15. `input_tokens` counts the
  cached tokens too, read and written. A row with the `cost_source` `carried_forward` is the sum of what
  a session used before that, and has no model.
- **Older sessions** only have the sum, in the `accumulated_*` columns of `sessions`, or in the first
  line of a `*.jsonl` file, which doesn't record the cache.
- **Model.** `usage_ledger.model`, or `model_name` in `sessions.model_config_json`.
- **Order.** Messages and ledger rows are only linked by their time, in whole seconds. A tool's result
  comes after the row of the call that asked for it.
- **Copies.** Copying a session copies its messages, not its ledger, so nothing is counted twice.
- **Compaction.** A ledger row with `is_compaction`. The summary is a message the user doesn't see
  (`userVisible: false`).
- **Subagents.** `parent_session_id`. Sessions of the type `hidden` are goose's own work and are skipped.
- **Exit code.** `toolResult.value.structuredContent.exit_code`, and `isError`. Without the exit code
  aioptim doesn't say how a command ended.
- **Refusals.** A result that starts with `The user has declined to run this tool`.
- **Times.** A result's time includes the wait for the user to allow the tool, so slow commands aren't
  found.
- **Reads.** There is no tool to read a file, so aioptim looks for commands that only show one, as it
  does for Codex. The older `text_editor` had `view`, with a `view_range`.
- **MCP tools** are named `extension__tool`, as goose's own `developer__shell` is.
