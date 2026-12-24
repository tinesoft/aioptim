# Harness store: Zed (`zed`)

Answers `.scratch/aigrep/issues/18-harness-store-zed.md`.

**Sources.** I read Zed's source at `zed-industries/zed@9d8742092a` (main, 2026-12-10). Links
below use `Z = https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf`.
I also used Zed's docs (`docs/src/ai/*.md` at the same commit) and aikill's path research
(`tinesoft/aikill@develop:.scratch/aikill/research/agent-path-zed.md`). That research is a
secondary source: I re-checked each claim from it that I use here against the source.
**Local inspection:** this machine has no Zed store (`~/.local/share/zed` and `~/.config/zed`
are both absent), so nothing below comes from a live database.

## TL;DR

- **Store:** one SQLite file, `<data_dir>/threads/threads.db`, with one table `threads`. Each
  row holds one **Session** (a "thread"). The transcript is a **zstd-compressed JSON** blob
  (`data_type = 'zstd'`). Old rows may hold plain JSON (`data_type = 'json'`).
- **aikill's "no project column" is out of date.** `folder_paths` / `folder_paths_order` were
  added in PR #50249 (2026-02-26, "Add folder_paths for project grouping"), along with
  `parent_id` and `created_at`. Rows written before that may still have `folder_paths` NULL.
- **Only the native "Zed Agent" writes here.** Threads run by external ACP agents (Claude Code,
  Codex, Gemini…) inside Zed are stored by those agents. Zed keeps only sidebar metadata for
  them, in a different database.
- **Resume: none by id.** Neither the CLI nor any `zed://` URL opens a thread by id. Fall back to
  `zed <project>` (open the project only) and tell the user to pick the thread from Thread
  History.
- **Support: recommend `partial`** (plan.md says `experimental`). The format is fully specified
  by open-source serde types, it has a project path, model, branch and tool calls, and it is
  versioned (`"version": "0.3.0"`). It lacks resume and per-message timestamps.

## 1. Store locations

`threads.db` lives at `paths::data_dir().join("threads").join("threads.db")`
([Z/crates/agent/src/db.rs#L460-L463](https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf/crates/agent/src/db.rs#L460-L463)). `data_dir()`
([Z/crates/paths/src/paths.rs#L144-L166](https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf/crates/paths/src/paths.rs#L144-L166)) resolves as:

| OS | Path |
|---|---|
| macOS | `~/Library/Application Support/Zed/threads/threads.db` |
| Linux / FreeBSD | `$XDG_DATA_HOME/zed/threads/threads.db` (default `~/.local/share/zed/...`) |
| Linux Flatpak | `$FLATPAK_XDG_DATA_HOME/zed/threads/threads.db` (typically `~/.var/app/dev.zed.Zed/data/zed/...`) |
| Windows | `%LOCALAPPDATA%\Zed\threads\threads.db` |
| WSL (Windows-side store) | `/mnt/c/Users/<user>/AppData/Local/Zed/threads/threads.db`. This follows from the Windows path; **no source documents it.** |

- **Override.** The `--user-data-dir DIR` CLI flag calls `paths::set_custom_data_dir`, and
  `data_dir()` then returns `DIR` itself
  ([Z/crates/cli/src/main.rs#L88-L97](https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf/crates/cli/src/main.rs#L88-L97),
  [#L482-L484](https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf/crates/cli/src/main.rs#L482-L484); paths.rs#L103-L120). Zed has **no env var**
  for this except the Flatpak `FLATPAK_XDG_DATA_HOME`, and aigrep cannot discover a custom
  `--user-data-dir` after the fact. Offer it as a config option.
- **Stateless mode.** With `ZED_STATELESS` set, threads go to an in-memory database and never
  reach disk (db.rs#L446-L447).
- **One file for all release channels.** `threads.db` is not scoped per channel:
  Stable, Preview and Nightly all share it. A code comment says the database is "shared between
  Zed instances" ([Z/crates/sqlez/src/connection.rs#L39-L43](https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf/crates/sqlez/src/connection.rs#L39-L43)).
- **No project-local store.** Every thread lives in the global file. No source mentions a
  `.zed/threads` directory.
- **Sidebar metadata (secondary database).** `sidebar_threads` lives in
  `<data_dir>/db/0-<channel>/db.sqlite`, where `<channel>` is `stable`, `preview`, `nightly` or
  `dev` ([Z/crates/db/src/db.rs#L192-L198](https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf/crates/db/src/db.rs#L192-L198),
  [Z/crates/release_channel/src/lib.rs#L216-L223](https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf/crates/release_channel/src/lib.rs#L216-L223)).
  It lists every agent's threads, external ACP agents included (`agent_id`; NULL means the native
  Zed Agent, see thread_metadata_store.rs#L1717-L1721), along with `folder_paths`, `archived` and
  `title_override`. It holds **no transcript.** The MVP does not need it. It is only useful for
  archived flags or for linking to external-agent sessions.
- **Legacy stores.** `~/.config/zed/conversations/` (old Assistant text threads) and LMDB
  `threads/threads-db.1.mdb` (agent v1) are mentioned by aikill. Current source has no reader for
  either: `paths.rs` defines no conversations directory, and nothing under `crates/agent*`
  references `heed`/LMDB. Ignore both. **Sources are silent** on whether old installs still have
  un-migrated data there.

## 2. Format and schema

### `threads` table ([Z/crates/agent/src/db.rs#L466-L505](https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf/crates/agent/src/db.rs#L466-L505))

```sql
CREATE TABLE threads (
  id TEXT PRIMARY KEY,          -- Session id (UUID v4, thread.rs#L1486)
  summary TEXT NOT NULL,        -- title
  updated_at TEXT NOT NULL,     -- RFC 3339
  data_type TEXT NOT NULL,      -- 'zstd' | 'json'
  data BLOB NOT NULL,
  parent_id TEXT,               -- added later: subagent's parent session id
  folder_paths TEXT,            -- added later (#50249): '\n'-joined absolute paths, sorted
  folder_paths_order TEXT,      -- ','-joined indices giving the user's original order
  created_at TEXT               -- added later; back-filled = updated_at for old rows
);
-- index threads_list_metadata(updated_at, created_at, id, parent_id, folder_paths, folder_paths_order, summary)
```

- Zed adds columns with `ALTER TABLE` and ignores the error if the column already exists. aigrep
  should therefore **read `PRAGMA table_info(threads)`** and treat any missing column as NULL.
- `PathList::serialize` joins paths with `\n` and the order indices with `,`
  ([Z/crates/util/src/path_list.rs#L120-L139](https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf/crates/util/src/path_list.rs#L120-L139)). A thread
  over a multi-root workspace has several paths. Use the first path in
  `folder_paths_order` order as `Session.project`.
- `LIST_THREADS_QUERY` (db.rs#L417) selects metadata without touching the blobs, which is cheap
  for listing.

### Blob

On write, Zed serializes `{...DbThread, "version": "0.3.0"}` to JSON and compresses it with zstd
at level 3 (db.rs#L536-L575). On read, it dispatches on `data_type` (db.rs#L718-L727). Then
`DbThread::from_json` checks `version`: `"0.3.0"` deserializes directly, and anything else
(`0.1.0`, `0.2.0` agent-v1 shapes) goes through `legacy_thread::SerializedThread` and is upgraded
(db.rs#L203-L216, legacy_thread.rs#L52-L86). aigrep should parse `0.3.0` and emit an
**adapter warning** for any other version.

`DbThread` fields (db.rs#L56-L97) that aigrep uses: `title`, `messages`, `updated_at`, `model`
(`{provider, model}`), `initial_project_snapshot`, `subagent_context` (`{parent_thread_id, depth}`),
and `detailed_summary`. All fields except `title`/`messages`/`updated_at` are `#[serde(default)]`.

`messages: Vec<Message>`, an externally tagged serde enum
([Z/crates/agent/src/thread.rs#L217-L222](https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf/crates/agent/src/thread.rs#L217-L222)):

```jsonc
{"User":  {"id": "<client msg id>", "content": [ {"Text": "..."} | {"Mention": {"uri": ..., "content": "..."}} | {"Image": {...}} ]}}
{"Agent": {"content": [ {"Text": "..."} | {"Thinking": {"text": "...", "signature": null}}
                        | {"RedactedThinking": "..."} | {"ToolUse": {"id","name","raw_input","input":{"type":"json","value":{...}},"is_input_complete","thought_signature"}} ],
           "tool_results": { "<tool_use_id>": {"tool_use_id","tool_name","is_error","content":[...],"output": <json|null>} },
           "reasoning_details": null}}
"Resume"
{"Compaction": {"Summary": "..."}}  |  {"Compaction": {"ProviderNative": {...}}}
```

The type definitions are UserMessageContent at thread.rs#L308-L315, AgentMessageContent at
thread.rs#L765-L773, LanguageModelToolUse at
[Z/crates/language_model_core/src/language_model_core.rs#L631-L667](https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf/crates/language_model_core/src/language_model_core.rs#L631-L667),
and LanguageModelToolResult at
[Z/crates/language_model_core/src/request.rs#L70-L77](https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf/crates/language_model_core/src/request.rs#L70-L77).
`tool_results` is an `IndexMap` keyed by `tool_use_id`.

## 3. Fields aigrep needs

| `Session`/`Message` field | Source in Zed | Notes |
|---|---|---|
| `id` | `threads.id` | UUID v4 |
| `project` | `folder_paths` (first path in `folder_paths_order` order) | Fallback: `initial_project_snapshot.worktree_snapshots[0].worktree_path`. If both are missing → empty project, and the session counts as an **Orphan**. |
| `project_exists` | `Path::exists(project)` | A remote (SSH/WSL) project is a path on the other host. Sources are silent on how `threads.folder_paths` represents remote projects (`sidebar_threads.remote_connection` exists for that). |
| `branch` | `initial_project_snapshot.worktree_snapshots[*].git_state.current_branch` ([Z/crates/project/src/telemetry_snapshot.rs#L33-L45](https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf/crates/project/src/telemetry_snapshot.rs#L33-L45)) | Captured when the thread is created (thread.rs#L1506-L1510). It is the branch at the start, not the current one. |
| `model` | `model.model` (plus `model.provider`) | Optional |
| `started` | `created_at` column (else `updated_at`) | Old rows: `created_at` was back-filled as `updated_at`. |
| `duration` | `updated_at - created_at` | Approximate |
| `Message.ts` | **not stored** | Messages carry no timestamp. Use the session's `started` for every message, or interpolate. Say so in the UI. |
| role User | `User` → `Text` / `Mention.content` | Text inside `Mention.content` is the attached file or symbol body. Index it, but mark it as context. |
| role Agent | `Agent.content[Text]` | Pull fenced code blocks out of the text as `Code`. |
| role Tool | `Agent.content[ToolUse]` + `tool_results[id]` | Generic fallback for any tool name |
| role Shell | `ToolUse.name ∈ {"terminal","sandboxed_terminal"}`; `input.value.command`, `input.value.cd`; output in `tool_results[id].content[Text]` | terminal_tool.rs#L50-L61, L279, L321 |
| role Diff | `ToolUse.name ∈ {"edit_file","write_file"}`; `input.value.path` | The diff itself is not in the input as a unified diff. `tool_results[id].output` holds tool-specific JSON (e.g. the edit result); its schema is internal. **Source review is silent** on whether it always includes a diff. Plan: show `raw_input`, and render a diff only when `output` has one. |
| `files_touched` | `input.value.path` of `read_file`, `edit_file`, `write_file`, `delete_path`, `move_path`, `copy_path`, `create_directory` | Tool names come from `const NAME` in `crates/agent/src/tools/*.rs` |
| Subagents | rows with non-NULL `parent_id` | Either nest them under the parent or index them as separate sessions. `depth` is in `subagent_context`. |

## 4. Resume

**No command resumes a thread by id.** I checked:
- **CLI flags.** The flags in [Z/crates/cli/src/main.rs](https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf/crates/cli/src/main.rs) open paths,
  set the data dir, choose WSL or a dev container, and so on. None takes a thread or session id.
- **URL schemes.** `zed://agent` accepts only `?prompt=<text>`, which opens the Agent Panel with a
  new prompt ([Z/crates/zed/src/zed/open_listener.rs#L228-L240](https://github.com/zed-industries/zed/blob/9d8742092a526bc4ed23267ffca6d72cbbd701bf/crates/zed/src/zed/open_listener.rs#L228-L240)).
- **Docs.** They describe restoring threads only from the in-app Thread History or the Threads
  Sidebar (`docs/src/ai/agent-panel.md` L48-L52).

The closest aigrep can do is `zed {project}`, which opens the project without the thread.
**Confirm plan.md's `none`.** Suggested `no_resume_why`: "Zed has no CLI or URL to open a thread
by id; reopen the project and pick it from Thread History."

## 5. Read-only safety

- Zed opens `threads.db` with a plain `sqlite3_open_v2(READWRITE|CREATE)` and a 5 s busy timeout
  (connection.rs#L28-L66). Unlike its main `db.sqlite`, it sets **no `journal_mode=WAL`** pragma
  (none appears in `crates/agent`). So the file uses SQLite's default rollback journal: a
  `threads.db-journal` file appears only while a write is in progress.
- Several Zed instances may write to it at the same time.
- **How aigrep should read it:**
  1. Open with `file:<path>?mode=ro` (`SQLITE_OPEN_READONLY`) and set a short busy timeout.
     Never use `immutable=1`, because Zed may be writing.
  2. Run a short read transaction, collect rows, and close.
  3. Decode the blobs outside the transaction so the SHARED lock does not stall Zed's saves.
  4. If the database is busy, retry, or copy the file to a temp location and read the copy.
- The `db/0-*/db.sqlite` file *is* in WAL mode (db.rs#L127-L134). If aigrep ever reads it, use
  `mode=ro`: that needs an existing `-shm` file or write access to the directory. Sources are
  silent on Zed's behaviour when a reader holds that database.

## 6. Support level

**Recommend `partial`.** This differs from plan.md's `experimental`.

- **For `partial`:**
  - The format is fully defined by open-source code and carries a version marker.
  - It has a project path (since Feb 2026), model, branch, roles and structured tool calls.
- **Against `full`:**
  - Zed has no resume.
  - Messages have no timestamps.
  - The blob schema is internal and changes often: 20+ fields have been added to `DbThread`.
  - Rows from before Feb 2026 may lack `folder_paths`.
  - External-agent threads are not in this store.

The `windsurf`/`kiro` rows in plan.md set the precedent: both are `partial` with no resume.

## 7. Fixture plan

The fixture is a minimal, secret-free SQLite database written by a test helper,
`tests/fixtures/zed/threads.db`, or better a `build_fixture.rs` that creates it at test time so
no binary is committed. It should contain:

1. **Current, full.** A `zstd` row with version `0.3.0` and `folder_paths` = `/tmp/aigrep-fx/zed-proj`
   (which does not exist, so it is an Orphan). Messages:
   - User text plus a `Mention`.
   - Agent text with a fenced ```` ```rust ```` block (Code).
   - `ToolUse terminal {command:"cargo test", cd:"zed-proj"}` with a text result (Shell).
   - `ToolUse edit_file {path:"src/main.rs", ...}` (Diff, files_touched).
   - `ToolUse read_file` (Tool).
   - `Thinking`.
   - `"Resume"`.
   - `{"Compaction":{"Summary":"..."}}`.

   Also `model {provider:"anthropic", model:"claude-…"}`, and `initial_project_snapshot` with a
   `git_state.current_branch = "main"`.
2. **Subagent.** A `zstd` row with `parent_id` = row 1's id and `subagent_context.depth = 1`.
3. **Legacy columns.** A `json` (uncompressed) row with `folder_paths` NULL and `created_at` NULL,
   to test the snapshot fallback and Orphan handling.
4. **Unknown version.** A row with `"version": "9.9.9"`, to test the adapter warning.

To get realistic JSON, either:
- run Zed with `--user-data-dir /tmp/zedfx`, do one short session in a dummy repo, then
  `sqlite3 threads.db "select writefile('t.zst', data) from threads"`, `zstd -d`, scrub the
  result, and hand-trim it; or
- copy the shapes above. Zed's own tests in `crates/agent/src/db.rs` (`#[cfg(test)]`) build
  `DbThread` values that show valid shapes.

## Where sources are silent

- How the WSL-side path resolves when Zed runs on Windows against a WSL project, and how
  `folder_paths` encodes remote (SSH/WSL) projects in `threads.db`.
- Whether old installs still have un-migrated LMDB (`threads-db.1.mdb`) or `conversations/`
  data. Current code does not read either.
- Any stable schema for `tool_results[].output` (for example, whether `edit_file` always
  includes a diff).
- Per-message timestamps: they do not exist.

## What aioptim's rules need

Added 2026-12-24 for ticket 12, from the source at `51241d4`. **Not checked on a real session.**

- **Tokens.** `cumulative_token_usage` in the thread: one sum for every call, also those of messages
  the user took back. `input_tokens` leaves out the cached tokens. `request_token_usage` has the last
  call after each prompt only, so aioptim doesn't use it.
- **Model.** Only the last one chosen, `model.model`; the sum counts for that one.
- **Times.** None but those of the thread.
- **Version.** `0.3.0`. aioptim reports threads of another version and skips them.
- **Project.** `folder_paths` is sorted by name, and `folder_paths_order` has the place of each.
- **Paths** start with the name of the folder: `shop/src/a.rs` for `/code/shop/src/a.rs`.
- **Exit code.** Only in the text: `Command "…" failed with exit code N.` The result isn't marked as an
  error.
- **Refusals.** An error with `denied by user` or `cancelled by user`, or `The user stopped this
  command`.
- **Read ranges.** `start_line` and `end_line`. A long file without them gives an outline that starts
  with `SUCCESS: File outline retrieved`, which shows none of its lines.
- **MCP tools** aren't marked, so they count as other tools.
