# Harness store: Mistral Vibe (`vib`)

Answers `.scratch/aigrep/issues/14-harness-store-mistral-vibe.md`.

**Primary source.** The `mistralai/mistral-vibe` repository (Apache-2.0) at tag `v3.2.2`, commit
`56f94359c8eceeb1480aed507d18c181400fbfb8` (2026-12-09). Paths below are relative to that tree. `R` =
`harness/runtimes/python/python/mistralai_vibe_local_harness` (the Unified Harness Runtime, which ships in
the same repo). The CLI front end ("vibe-rs", the Rust TUI) is **not** in this repo, so its flag parser
was not read; the CLI facts come from the CLI's own built-in skill and its end-to-end test scenarios.

**Local store.** None on this machine: `~/.vibe` does not exist and `VIBE_HOME` is unset, and there is
no `/mnt/c`. Everything here comes from the source, not from a real store.

## TL;DR

- Store root (the **save dir**): `$VIBE_HOME/logs/session/`, with `VIBE_HOME` defaulting to `~/.vibe`.
  The `session_logging.save_dir` config key overrides it. This **matches** the mock's
  `~/.vibe/logs/session`.
- There are **three generations** of on-disk format. aigrep needs two of them:
  1. **Unified store (Vibe ≥ 3.0, the current one):** `<save_dir>/unified/<session_id>/`. It is a
     content-addressed, versioned store (`mistral.vibe.unified-session-store/v1`, minor 1–12), made of
     `CURRENT` → `generations/<16 digits>/manifest.json` → `projection-state.json` + `chunks/<sha256>.json[.gz]`,
     plus `journal/*.jsonl`, `meta.json`, `tool-calls.jsonl` and others.
  2. **Legacy folder (Vibe 2.x):** `<save_dir>/session_<YYYYmmdd_HHMMSS>_<id[:8]>/meta.json` + `messages.jsonl`
     (OpenAI-style chat messages, one per line). Vibe 3 still lists these and imports them on resume.
  3. Vibe 1.x single-JSON sessions: unsupported by Vibe itself since 3.0. aigrep should skip them.
- Resume: `vibe --resume <SESSION_ID>`. It accepts the full id or the 8-character short id and works
  from any folder. This **matches** the mock's `vibe --resume {id}`.
- Recommended support level: **partial ◐**, not `full`. The legacy format is simple, but the current
  format is a private, fast-moving persistence format with a documented change already rolling out
  (the append-only log layout, ADR 0022). See "Support level".

## Store locations

| OS | Default save dir | Source |
|---|---|---|
| Linux / macOS | `~/.vibe/logs/session/` | `vibe/utils/vibe_home.py` (`Path.home() / ".vibe"`), `vibe/core/paths/_vibe_home.py` (`SESSION_LOG_DIR = VIBE_HOME / "logs" / "session"`) |
| Windows | `%USERPROFILE%\.vibe\logs\session\` | Same code. `Path.home()` resolves to the user profile on Windows. There is no `%APPDATA%` or XDG special case. |
| WSL | Linux side: `~/.vibe/logs/session/`. A Windows-side store would be `/mnt/c/Users/<user>/.vibe/logs/session/`. | **Sources are silent on WSL.** The path is inferred from the Windows rule above. |

Overrides, in the order the code resolves them:

- `VIBE_HOME` env var replaces `~/.vibe`. It is expanded with `expanduser().resolve()`
  (`vibe/utils/vibe_home.py`). It is documented in the built-in skill
  `vibe/plugins/builtins/vibe/skills/vibe/SKILL.md` ("Vibe home directory defaults to `~/.vibe` but can
  be overridden via the `VIBE_HOME` environment variable").
- `session_logging.save_dir` in `config.toml` replaces the whole save dir. It is empty by default, which
  falls back to `SESSION_LOG_DIR` (`vibe/core/config/models.py`, `SessionLoggingConfig`). It can be set
  in the user `~/.vibe/config.toml` or in a project-local `.vibe/config.toml` (trusted folders only).
  Per the settings layer it can also be set as `VIBE_SESSION_LOGGING__SAVE_DIR`, which is **inferred**
  from the `VIBE_` prefix convention in the skill and not verified for nested keys. aigrep should read
  `$VIBE_HOME/config.toml` for `[session_logging] save_dir` and fall back to the default.
- `session_logging.session_prefix` (default `"session"`) changes the legacy folder prefix only.
- `session_logging.enabled = false` means nothing is written. Those sessions are absent, not orphaned.

**Project-local stores:** none. A project's `.vibe/` holds config, hooks, skills and agents, never
sessions (SKILL.md "Project-Local Configuration"). Every session from every project lives in the one
save dir, keyed by its recorded working directory.

Siblings of the save dir that aigrep must **not** confuse with sessions:

- `~/.vibe/logs/vibe.log` (app log)
- `~/.vibe/logs/acp/` (ACP protocol logs, `vibe/acp/acp_logger.py`)
- `~/.vibe/vibehistory` (typed prompts only)
- `~/.vibe/worktrees/` and `~/.vibe/scratch/` (working folders of worktree and projectless sessions)

## Format 1: Unified store (Vibe 3.x, current)

Vibe 3.0.0 (2026-10-15) "Removed the retired legacy execution runtime … read-only imports of Vibe 2.0+
session folders (meta.json and messages.jsonl). Vibe 1.x single-JSON sessions are no longer
supported." (`CHANGELOG.md`). Since 2.26.0 (2026-10-05), all sessions run on the Unified Harness.

### Layout of one session

`<save_dir>/unified/<session_id>/`. The path comes from `unified_session_dir()` in
`vibe/app_server/_unified_scheduled_loops.py` and `UnifiedSessionCatalog._unified_root` in
`R/vibe/_session_catalog.py`. The session id matches `^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$`, and in
practice it is a UUID (`R/vibe/_storage.py`, `_SESSION_ID_PATTERN`; e2e test
`client-e2e/scenarios/startup/resume_by_id.py`).

| File | Owner | Content |
|---|---|---|
| `CURRENT` | runtime | `CurrentPointerV1`: `store_format: "mistral.vibe.unified-session-store/v1"`, `store_format_minor`, `session_id`, `generation` (16 digits), `snapshot_sequence`, `manifest_sha256`. With minor 12 it may instead say `layout: "log"` (see below). |
| `generations/<gen>/manifest.json` | runtime | `GenerationManifestV1`: `checkpoint`, `runtime_state`, `projection_state` (each `{path, sha256, chunks?}`), `recovery_journal_segment {path: "journal/<seq:016>.jsonl", first_sequence}`, `created_at`, `execution_state` (`quiescent` / `recoverable`). |
| `generations/<gen>/projection-state.json` | runtime | The **public transcript** projection. Its `snapshot.history.entries` is detached into pool chunks when `projection_state.chunks` is set. This is what aigrep should index. |
| `generations/<gen>/checkpoint.json` | runtime | Model context (`context.messages`), which compaction replaces. Do not index it as the transcript. |
| `generations/<gen>/runtime-state.json` | runtime | Execution state. Not needed. |
| `chunks/<sha256>.json` or `.json.gz` | runtime | A JSON array of transcript items (canonical JSON, RFC 8785). Gzip appears from minor 11. The digest is of the uncompressed bytes. The full list is the concatenation of the chunks named, in order, by the descriptor's `chunks`. |
| `journal/<seq>.jsonl` | runtime | Records written after the last generation (`ProjectionDeltaRecordV1`, `ActionResultRecordV1` and others). They are folded into a new generation "at every turn end, idle settle and configuration change" (ADR 0022). |
| `meta.json` | app server | `SessionMetadata` (see "Fields" below). Atomic replace via temp file plus `os.replace` (`vibe/core/session/metadata.py`). |
| `tool-calls.jsonl` | app server | One line per tool call, keyed `(session_id, tool_call_id)` (ADR 0006). |
| `host-effects.jsonl` | app server | Transcript rows the app server authors. Present only for "target" sessions. |
| `listing-summary.json`, `history-index/`, `documents/`, `quarantine/`, `scheduled-loops.json` | various | Listing caches, skeletons, the log layout's documents, and bad files set aside. Not needed. |

Sources: `R/vibe/_storage.py` (constants near the top, `CurrentPointerV1`, `GenerationManifestV1`,
`StoredFileV1`, the generation writer around the `"checkpoint.json"` / `"manifest.json"` writes);
`docs/adr/0006-local-sessions.md`; `docs/adr/0022-session-store-as-an-append-only-log.md`.

Version markers to gate on: `CURRENT.store_format` must equal
`mistral.vibe.unified-session-store/v1`, and `store_format_minor` was ≤ 12 at v3.2.2 (`STORE_FORMAT_MINOR
= 10` written, `READABLE_STORE_FORMAT_MINOR = 12`). Each manifest also carries `manifest_version: 1` and
`checkpoint_version: 1`. Per plan.md, show any higher minor as an adapter warning.

**Coming change (ADR 0022, status "Accepted (reader); the writer follows in a later release"):** a session
may become an append-only log. `CURRENT` then has `layout: "log"` and names no generation, and records
live in `logs/<first seq:016>-<log id>.jsonl` (sealed logs may be `.jsonl.gz`). Each log starts with
`log_header`, then a `checkpoint` record. v3.2.2 reads this layout but never writes it, so a real
store will start containing it after a future release. An adapter written today must at least detect
`layout: "log"` and warn.

### Transcript entries (projection history)

The public history entry types are defined in
`R/session_api/app_server/session/models/history.py`. Every entry has `id`, `index`, `turn_id`,
`generation_status`, `created_at` / `updated_at` (Unix ms) and `type`:

| `type` | Key fields | aigrep `Role` |
|---|---|---|
| `message`, `role: "user"` | `content: [ContentBlock]` (`{type:"text", text}`, image, resource_link, embedded_resource) | `User` |
| `message`, `role: "assistant"` | `content` | `Agent`. Split fenced blocks into `Code`. |
| `message`, `role: "context"` / `"system"` | `kind` (`task`, `message`, `result`, `capability_source`, `input`) | skip, or `Tool` for subagent results |
| `reasoning` | `summary`, `text` | skip, or `Agent` (hidden) |
| `tool_call` | `tool_call_id`, `tool_kind` (`builtin`, `local`, `mcp`, `client`, `plugin`, `connector`), `name`, `arguments` | `Tool`. Use `Shell` when `name` is the bash/shell tool. |
| `tool_result` | `tool_call_id`, `name`, `result`, `error`, `duration_ms`, `content` | `Tool` or `Shell` output |
| `file_change` | `changes: [{path, kind: create/modify/delete/rename, old_path, diff}]`, `status` | `Diff`, plus `files_touched` |
| `plan`, `checkpoint`, `notice`, `error`, `resource` | — | skip. A `checkpoint` with `checkpoint_kind` `model_change` has `details.model`, and `relocation` has `details.workdir`. |
| `encrypted`, `unknown` | — | skip and count |

**Caveat: inferred, not verified on a real store.** The code shows that the projection snapshot's
`history.entries` (`_PROJECTION_HISTORY_PATH = ("snapshot","history","entries")` in `_storage.py`) are
these public `HistoryEntry` objects (`R/vibe/_projection.py` builds them via
`state.history.entries`). I did not confirm byte-for-byte that the stored chunk items equal the
`session/read` wire shape (aliases or camelCase could differ). The fixture step below settles this.

The built-in shell tool's name was not pinned down in this pass. Map `Shell` by observing the fixture.

## Format 2: Legacy folder (Vibe 2.x)

`<save_dir>/<prefix>_<YYYYmmdd_HHMMSS>_<first 8 chars of session_id>/`. The glob is `session_*`, and
lookup by id uses `session_*_<id[:8]>` (`vibe/core/session/session_loader.py`; the folder name is
built in `tests/acp/conftest.py`).

- `meta.json`: the same `SessionMetadata` keys as below (`session_id`, `start_time`, `end_time`,
  `git_branch`, `environment.working_directory`, `title`, `total_messages`, …).
- `messages.jsonl`: one `LLMMessage` per line (`vibe/core/types.py`): `role` ∈
  `system | user | assistant | tool`, `content`, `reasoning_content`, `tool_calls:
  [{id, function:{name, arguments(JSON string)}}]`, `tool_call_id`, `name`, `tool_result`, `message_id`,
  `injected`, `manual_shell`, `context_boundary: "compaction"`. **There are no per-message timestamps.**
  Use `meta.start_time` and interpolate, or give every message the start time.
- A session is valid only when both files exist, every line is a JSON object, and the log is not empty
  unless `total_messages == 0` (`SessionLoader._read_validated_session`).
- Vibe 3 treats these folders as read-only, untrusted input (`vibe/app_server/_legacy_import.py`).
  Resuming one **imports it into a new Unified session**, so a resumed legacy session reappears under
  `unified/` with a new id and "provenance" (ADR 0006). The source folder is not modified.
  **Sources are silent** on whether the new session keeps a pointer to the legacy id that aigrep could
  use to deduplicate. Check `meta.json` in the fixture.

## Fields aigrep needs (`Session` / `Message` in plan.md)

From `meta.json` (`SessionMetadata`, `vibe/core/types.py`), shared by both formats:

| aigrep field | Vibe source |
|---|---|
| `id` | `meta.session_id`. In the unified format it also equals the folder name. |
| `project` | `meta.origin_directory` (where the session started) or else `meta.environment.working_directory` (follows `/cd` and relocations). Prefer `origin_directory`, then `environment.working_directory`. |
| `project_exists` | Stat that path. Sessions in `~/.vibe/scratch/<…>` (projectless) and `~/.vibe/worktrees/<…>` (managed worktrees) are working folders, not projects. Mapping a worktree back to its repo needs `git_commit`/`branch` or `projects.toml`, which **was not researched**. |
| `branch` | `meta.git_branch` (nullable) |
| `model` | `meta.config.active_model` (alias) / `meta.config.model_name` (provider name). These were recorded from 3.0 ("Session meta.json records the active model…", CHANGELOG 3.0.0). Later switches show up as `checkpoint` entries with kind `model_change`. |
| `started` | `meta.start_time` (ISO 8601; naive means local time, per `session_index._convert_to_utc_iso`) |
| `duration` | `meta.end_time − start_time` when `end_time` is set. Otherwise use the last entry's `updated_at`. |
| parent / subagent | `meta.parent_session_id` and `meta.child_sessions`. Subagents and forks (`/branch`) are separate session folders. aigrep should probably index forks and hide subagents, or fold subagents under their parent. |
| title | `meta.title` (`title_source` auto/manual). Not in plan.md's model, but useful for display. |
| `source_path` | the session folder |

Per message (unified): `ts` = `created_at` (ms); `text` from the `content` text blocks; `files_touched`
from `file_change.changes[].path`, and from `tool_call.arguments.path` for file tools; `diff_lines` from
`file_change.changes[].diff`; `shell_output` from the matching `tool_result.result`, joined on
`tool_call_id`.

## Resume

`vibe --resume <SESSION_ID>`, run from the project directory (any directory works).

- The CLI's own skill: "`vibe --resume [SESSION_ID]`: specific session; without an id, opens the
  Sessions page" (`vibe/plugins/cli/vibe-cli/skills/cli/SKILL.md`). The shared skill adds that
  "`--resume <SESSION_ID>` resolves the session by id regardless of which folder it ran in"
  (`vibe/plugins/builtins/vibe/skills/vibe/SKILL.md`).
- It takes the full UUID (`client-e2e/scenarios/startup/resume_by_id.py` passes
  `("--resume", "00000000-0000-4000-8000-000000000003")`). It also takes the 8-character short id
  (CHANGELOG 3.2.1: "the `/sessions` preview lists the highlighted session's short ID, as `vibe --resume`
  takes it"; legacy lookup by `id[:8]` in `session_loader.py`). Use the full id in the template.
- `vibe -c` / `--continue` resumes the most recent session for the current folder (and terminal).
- Edge cases: resuming a legacy 2.x session creates a **new** Unified session; it does not continue in
  place. A log-layout session opened by a build older than its writer is read-only
  (`store_requires_newer_writer`, ADR 0022). A session whose working directory is gone: **sources are
  silent** on whether resume refuses it or relocates it.
- Not verified: the Rust CLI's argument parser itself, which is not in this repo. Also not verified:
  whether `--resume` accepts a flag-style `--resume=<id>`.

**plan.md entry:** `verify (~/.vibe, or VIBE_HOME)` → confirmed as `vibe --resume {id}`, with store glob
`{VIBE_HOME:-~/.vibe}/logs/session/{unified/*/CURRENT,session_*/meta.json}`, subject to the
`save_dir` override.

## Read-only safety

- **No database.** No SQLite or LevelDB, so there is no WAL or LevelDB lock to worry about.
- **Writes are atomic.** `CURRENT`, manifests, chunks and `meta.json` are each written to a temp file,
  fsynced, then renamed into place (`_write_pooled_chunk`, `_replace_document`, `persist_metadata`).
  A reader therefore never sees a half-written document. Chunks are immutable and content-addressed.
- **Journals are appended live** (fsynced per record). The last line of a `journal/*.jsonl` or
  `logs/*.jsonl` may be torn: skip a final line that does not end in `\n` or fails to parse.
- **Race.** `CURRENT` can move to a newer generation between reading it and reading the manifest, and
  old generations and chunks may be garbage-collected. Read `CURRENT` → manifest → chunks. If a file is
  missing, re-read `CURRENT` and retry once, then fall back to the previously indexed copy.
- **Leases.** A running process holds an advisory lock on `active/<session_id>.lock` (and writes
  `<id>.lock.json` diagnostics). This is `fcntl` on POSIX and `msvcrt.locking` on Windows, under the
  store root (`SessionLease` in `R/vibe/_storage.py`; "the on-disk lease format … is public"). aigrep
  must **never open these lock files** (opening with `r+b` or taking the lock could block a
  writer). A lease shows that the session is live, and aigrep can show it as "running" by checking for
  the file's presence only.
- Open everything read-only, write nothing under `~/.vibe`, and never touch `.session-index.json`,
  `listing-summary.json` or `history-index/` (shared caches that Vibe rewrites). Other Vibe builds read
  `quarantine/` and `meta.json.unreadable-*` files; ignore them.
- Do not use `vibe-app-server`'s `session/read` JSON-RPC as a reader. It is a full Vibe process that
  takes leases, sweeps stale leases and writes catalogues, so it is not read-only.

## Support level

plan.md says `full`. **Recommend `partial` (◐) for the MVP.** If the adapter only reads `meta.json`
plus the legacy `messages.jsonl`, it could even be `experimental`.

- For: `meta.json` is a stable, documented, both-ways-compatible contract (ADR 0006) that carries every
  session-level field aigrep needs. Resume is a clean `vibe --resume {id}`. The transcript entries are
  rich (typed tool calls, file changes with diffs, timestamps).
- Against `full`:
  - The transcript sits in a **runtime-private** store. ADR 0006: "Execution restoration uses
    Runtime-private durable state. Public snapshots and events are projections, never restore formats".
    The store's own comments allow evolution "independently of client projections".
  - The format has 12 minor versions since October 2026, and a layout change (log layout) is already
    accepted and awaiting its writer.
  - Reading needs chunk reassembly, optional gzip, and journal replay for the in-flight turn. The
    projection-delta journal semantics were **not** fully researched here, so the safe MVP is to read
    only the latest committed generation and accept that the current turn of a running session lags
    until its turn ends.
- Upgrade to `full` after the adapter passes against fixtures from both layouts (generation and log)
  and a real 2.x folder.

## Fixture plan

Recording sessions needs a model. Use any provider configured with a throwaway key, or a local
OpenAI-compatible server (the CHANGELOG says providers without an API-key env var work).

1. Run in a throwaway home: `export VIBE_HOME=$(mktemp -d)`, a scratch git repo on branch
   `fixture`, `trusted_folders` set for it.
2. Session A (all roles): ask for a small file to be created and then edited (yields `file_change`
   with `diff`), a shell command (`tool_call` + `tool_result` with output), and an answer containing a
   fenced code block (`Code`). Then `/model` switch once (`checkpoint` `model_change`).
3. Session B: a one-prompt session started in a folder that is then deleted (orphan).
4. Session C: a `/branch` fork of A (checks `parent_session_id`). Optionally, a subagent call.
5. Legacy 2.x: install `mistral-vibe==2.26.1` with `uvx`/`pipx` against a separate `VIBE_HOME`, and
   record one short session to get `session_*/meta.json` + `messages.jsonl`. Then resume it with 3.2.2
   to capture the import's provenance fields.
6. Copy `$VIBE_HOME/logs/session/` into `fixtures/vib/`. Drop `active/`, `listing-summary.json`,
   `.session-index.json` and `history-index/`. Scrub `meta.json.username`, `meta.experiments`,
   `environment.*` paths (replace them with `/home/fixture/...`) and any `.env` content.
   **Do not copy `$VIBE_HOME/.env`, `oidc_tokens.json` or `mcp_oauth_tokens.json`.** Chunk names are
   SHA-256 digests of their content, so editing a chunk breaks its name. Either keep the transcript
   secret-free from the start or have the adapter not verify digests (recommended: don't verify).
7. Add a hand-written `CURRENT` with `store_format_minor: 13` and one with `layout: "log"` to
   test the "unknown schema → adapter warning" path.

## Differences from plan.md / the mock

- Store path: **matches** (`~/.vibe/logs/session`, `VIBE_HOME`). It **adds** the
  `session_logging.save_dir` override and the `unified/` subfolder; the real per-session data is two
  levels deeper than the mock's path suggests.
- Resume `vibe --resume {id}`: **matches**.
- Support `full`: **differs**. `partial` is recommended (see above).
- The mock's `model:'devstral'` is plausible, but the model comes from `meta.config.active_model`, which
  sessions older than 3.0 lack.
- Not modelled in plan.md: forks and subagents as separate sessions, session titles, and legacy-to-Unified
  imports that create a duplicate session under a new id.

## What aioptim's rules need

Added 2026-12-24 for ticket 16, from the source at `41cad90` (v3.2.9), and v2.20.0 and v2.26.1 for the old
format. **Not checked on a real session.** It corrects "Transcript entries" above, which describes what
the app server sends, not what is stored.

- **Entries.** The stored ones have camelCase keys (`createdAt`, `updatedAt` in milliseconds). There is no
  `tool_call` or `tool_result`: a tool is one `effect`, with `detail.toolName`, `detail.input` and
  `state {status, output, error, approvalSource}`. A checkpoint has `kind`, not `checkpoint_kind`.
- **Tokens.** One sum per session: `snapshot.session.tokenUsage` in the state file, and since 3.2.9 at the
  latest a copy in `meta.json` (`token_usage`). `inputTokens` includes `cachedInputTokens`. Compactions are
  in it. Subagents and forks have their own. Version 2 has `stats.session_prompt_tokens`,
  `session_cached_tokens` (late versions) and `session_completion_tokens` in `meta.json`.
- **Responses.** Nothing marks where one ends. aioptim starts another after a tool has ended, and
  counts tools that overlap in time as asked for together.
- **Tools.** `file_system.read_file`, `.write_file` (`path`), `.edit` (`file_path`), `.bash` (`command`),
  `process.start` (in the background), `agents.spawn`; MCP tools are `mcp_<server>.<tool>`, connectors
  `connector_<name>.<tool>`. Version 2 has the names without the group, and `file_path` everywhere.
- **Errors.** `state.status` `failed`, with `error.code` `tool_denied` when refused; `cancelled` and `skipped`.
  A command that exits with an error is `completed`: see `output.structured_content.returncode`.
  Version 2 has `<tool_error>` and `<user_cancellation>` in the text.
- **Times.** From `createdAt` to `updatedAt`, which has the wait for approval in it. aioptim leaves the time out
  when `approvalSource` is `user`. Version 2 has no times.
- **Reads.** `offset` counts from 0 in version 3 and from 1 in version 2. The result has the real `offset` and
  `lines_read`.
- **Forks and imports** start with copies of the messages, whose ids start with `imported-`, without tools
  or tokens. A fork has a `parentSessionId`, like a subagent.
- **Not read:** the journal of a turn that is still running, and the log layout, which gives a warning.
- **Later rules.** An edit has `old_string` and `new_string`. A search has `match_count`. A read that was not cut
  gives the number of lines in the file. The wait for approval has no time of its own.
- **Add-ons.** aioptim doesn't read this harness's own setup yet, so it doesn't note which it used.
