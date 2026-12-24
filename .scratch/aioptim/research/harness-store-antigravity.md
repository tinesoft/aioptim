# Research: Antigravity (`agy`) harness store

Ticket: `.scratch/aigrep/issues/10-harness-store-antigravity.md`. Researched 2026-12-10.
No local Antigravity store exists on the research machine (`~/.gemini` is absent), so nothing below was
checked against real files. Everything comes from the sources listed at the end.

## Summary

- **Antigravity is three surfaces sharing `~/.gemini/`**: the `agy` CLI, the Antigravity 2.x desktop app, and
  the Antigravity IDE (a VS Code fork). Each has, or had, its own store root:
  - `~/.gemini/antigravity-cli/` is the CLI.
  - `~/.gemini/antigravity/` is the desktop app, and the IDE from v2.6.0.
  - `~/.gemini/antigravity-ide/` is the IDE up to v2.5.5 (legacy).
- **The current format is SQLite, not plain protobuf.** One `conversations/<uuid>.db` file per session, with
  `-wal`/`-shm` side files. Each row holds a protobuf-encoded *step*. The older `conversations/<uuid>.pb`
  files are **AES-256-GCM-encrypted** protobuf, so they cannot be decoded "without a schema", or at all,
  unless the app's embedded key is used.
- **A readable JSONL transcript sits next to each session**:
  `brain/<uuid>/.system_generated/logs/transcript_full.jsonl` (or `transcript.jsonl`). This is the easiest
  thing to parse.
- **Resume exists for CLI sessions**: `agy --conversation <id>` (aliases `-r`/`--resume`, since 1.5.16),
  run from the project dir. Desktop-app sessions can be imported into the CLI through the `/resume` picker's
  "Other" tab. No documented command resumes an app session by id.
- **Recommended support level: partial**, not experimental. That covers the CLI and the app, read from the
  transcript JSONL first and the `.db` second. Legacy encrypted `.pb` files get metadata only (count and
  mtime) plus an adapter warning.

## Differences from `plan.md` and the mock

| item | `plan.md` / mock | finding |
|---|---|---|
| store path | mock: `~/.antigravity/conversations`; plan: "believed under `~/.gemini/antigravity/`" | The mock is wrong. The plan is right but incomplete: the roots are `~/.gemini/antigravity/`, `~/.gemini/antigravity-cli/` and legacy `~/.gemini/antigravity-ide/`, each with `conversations/` and `brain/` |
| format | "protobuf `.pb`" | Current: SQLite `.db` (CLI since 1.0.4, and the app). `.pb` is legacy and **encrypted**. A transcript JSONL also exists |
| resume | `none: "reopens in the app only"` (mock `res:null`) | Wrong for CLI sessions: `agy --conversation {id}` (or `agy -r {id}`) from the project dir. App sessions: no by-id command; import them via `/resume` → Other |
| support | experimental | Partial is justified for `.db` and JSONL. Experimental applies only to the legacy `.pb` |

## Store locations

| surface | root | evidence |
|---|---|---|
| `agy` CLI | `~/.gemini/antigravity-cli/` (`conversations/`, `brain/`, `cache/last_conversations.json`, `cache/projects.json`, `settings.json`) | CLI CHANGELOG 1.5.15 ("keep all saved conversations in `~/.gemini/antigravity-cli/conversations`"), 1.0.4 (`cache/projects.json`); `/resume` docs (`cache/last_conversations.json`); CLI reference (`settings.json`) |
| Desktop app 2.x, IDE ≥ 2.6.0 | `~/.gemini/antigravity/` (`conversations/`, `brain/`, `code_tracker/`, `implicit/`, `context_state/`, `user_settings.pb`, …) | Forum thread 197919 (community, Nov 2026, describing v2.6.0's move to `~/.gemini/antigravity/`); devboy-core docs (layout); forum thread 142054 (`.pb` path on Windows) |
| IDE ≤ 2.5.5 (legacy) | `~/.gemini/antigravity-ide/` | Forum thread 197919; mehdawimohamed exporter (`~\.gemini\antigravity-ide\conversations`, `…\brain`) |
| backups | `<root>/conversations_backup/`, `~/.gemini/antigravity-backup/`, CLI `conversations_precompact/` | deveduar exporter `exporter.py` (`_roots`, backup scan); CLI conversations docs (`conversations_precompact/`) |

- **Per OS.** No official source gives per-OS paths for conversations. Every source uses home-relative
  `~/.gemini/…`:
  - macOS: the forum post refers to "your Mac under `~/.gemini/antigravity-ide/`".
  - Windows: `%USERPROFILE%\.gemini\…`, per the Windows-first exporter and forum 142054. The IDE also keeps
    VS Code state in `%APPDATA%\Antigravity\User\workspaceStorage\<hash>\state.vscdb`, but that holds UI
    state, not conversations.
  - Linux: assumed to be `~/.gemini/…` like the others (deveduar uses `Path.home()` on every OS). **Sources
    are silent** on Linux specifically.
  - WSL: a Windows-side store would be `/mnt/c/Users/<user>/.gemini/antigravity*/`. This is inferred; **no
    source covers WSL**.
- **Env-var override: none documented.** The CLI reference lists only `GEMINI_API_KEY` and `$EDITOR`. A
  community feature request for a configurable path (suggested name `ANTIGRAVITY_BRAIN_PATH`, May 2026) has
  no staff reply.
- **Project-local stores: none.** CLI 1.0.4 "decoupled project discovery from local `.antigravitycli`
  workspace directories" into `~/.gemini/antigravity-cli/cache/projects.json`. The `.agents/` folders in a
  project hold config only (MCP and skills), per the migration guide.

## Format and schema

There is no published schema for any of these formats. Google's docs only say "saved conversations are
SQLite databases", and that their size includes WAL files. The `.proto` files are not public: the
`google-antigravity/antigravity-cli` repo holds docs, examples and the changelog, with no source. Everything
about field numbers below comes from **third-party reverse engineering**, mainly the deveduar
`antigravity-session-export` source.

1. **`conversations/<uuid>.db`, SQLite (current).** CLI 1.0.4: "Added SQLite (.db) conversation support and
   will be CLI's conversation format. Fixed a bug when importing SQLite conversation from Antigravity 2.0".
   That wording shows the app writes `.db` too.
   - **Steps table.** It has `step_type` (int) and `step_payload` (protobuf blob) columns. deveduar locates
     the table by those column names rather than a fixed table name.
   - **`trajectory_metadata_blob`.** Its `id='main'` row has a protobuf `data` blob. Field 7, or a nested
     field 1→{1,2}, holds the workspace `file://` URI.
   - **`trajectory_meta`.** Has `trajectory_id` and `cascade_id` columns.
   - **Step types.**
     - 14 is user input; its text is at payload field 19 → 2 or 1.
     - 15 is the planner (agent) response; its text is at field 20 → 1 or 8.
     - Field 5 → 1 is a `Timestamp{seconds=1, nanos=2}`.
     - Tool steps are types {5, 7, 8, 9, 21, 23, 28, 81, 82, 90}. Which type is which tool is **not
       documented anywhere**.
   - **Encrypted tool results.** Some tool results are themselves encrypted blobs, with magic prefixes
     `01be3ef6fb` and `0172c8da7c` (deveduar `content.py`).
   - **Schema version marker: none found.**
2. **`brain/<uuid>/.system_generated/logs/transcript_full.jsonl` / `transcript.jsonl`.** The CLI CHANGELOG
   names both files (1.5.22, 1.5.26), and deveduar gives the path.
   - Each line is one step, as JSON with these keys:
     - `type`: `USER_INPUT`, `PLANNER_RESPONSE` / `CORTEX_STEP_TYPE_PLANNER_RESPONSE`, `SYSTEM_MESSAGE` or
       `GENERIC`
     - `source`: e.g. `USER_EXPLICIT`
     - `content` / `response`
     - `created_at` / `createdAt`
     - `step_index` / `stepIndex`
     - `status`
     - `toolCalls`: `name` and `args` / `argumentsJson`
   - User text is wrapped in `<USER_REQUEST>…</USER_REQUEST>`.
   - The workspace URI appears within the first ~50 lines.
   - deveduar prefers `transcript_full.jsonl` over `transcript.jsonl`, then `.db`, then `.pb`.
   - The rest of `brain/<uuid>/` holds artifacts (plans, `.md` files), not the conversation (forum 134342).
3. **`conversations/<uuid>.pb`, legacy, encrypted.**
   - Layout: a 12-byte nonce, then AES-256-GCM ciphertext with a 16-byte tag. The key is a constant built
     into the client, which deveduar ships as `LEGACY_KEY` in `src/legacy_pb.py`.
   - After decryption, the protobuf has steps at field 2, the trajectory id at field 1, the session id at
     field 6, and metadata at field 7.
   - Users on the forum describe these files as "encrypted somehow" (forum 134342).
4. **Sidebar index, not sessions.** `agyhub_summaries_proto.pb` is the app's conversation-list index
   (keisksw/antigravity-chat-recovery). aigrep should ignore it.

**Can the protobuf be decoded without a published schema?**
- **`.db` step payloads: yes, partly.** The protobuf wire format is self-delimiting, so a generic
  varint/length-delimited walker (about 60 lines, as in deveduar's `db.py`) recovers user and agent text,
  timestamps and the workspace URI. The field numbers are reverse-engineered and may change without notice.
  Tool-step semantics are unmapped, and some tool results are encrypted.
- **Legacy `.pb`: only after decrypting with the app's embedded key.** I recommend **not** shipping that key
  in aigrep, for legal/ToS reasons; treat `.pb` as metadata-only.
- **Transcript JSONL needs no protobuf at all**, which is why it should be the primary source.

## Fields aigrep needs

| field | source | status |
|---|---|---|
| session id | file stem `<uuid>` (`.db` / `.pb` / `brain/<uuid>`) | ok. The CLI shows an 8-char short id; `--conversation` takes the full id or a unique prefix (`/resume` docs) |
| project path | workspace `file://` URI (`trajectory_metadata_blob` field 7, or JSONL); also `cache/last_conversations.json` (workspace → latest id) | ok (reverse-engineered). Windows URIs look like `file:///C:/…`, so strip the leading `/`. Orphan = URI path no longer exists |
| git branch | — | **sources silent**; nothing found |
| model | — | **sources silent** for the stored format. Changelog mentions per-conversation models exist, but no field is mapped |
| timestamps / duration | per-step `Timestamp` (field 5→1) or JSONL `created_at`; first and last step give the duration | ok |
| title | first non-empty line of the first user prompt; `/rename` titles live in a store aigrep has not located | partial |
| roles: user / agent | step 14 / 15; JSONL `USER_INPUT` / `PLANNER_RESPONSE` | ok |
| tool | step types in the tool set; JSONL `toolCalls` | partial (names are in JSONL; numeric types are unmapped in `.db`) |
| shell / diff / code | JSONL `toolCalls` args (command, file edits); code blocks from Markdown fences in agent text | partial. Which tool names map to shell and diff needs a real fixture. **Sources silent** |
| files touched | tool-call args; `code_tracker/` in the app root | unverified |

## Resume

- **CLI.** These come from the CLI reference, the `/resume` docs and CHANGELOG 1.5.16:
  - `agy --conversation <id>` resumes a session by id. `agy -r <id>` and `agy --resume <id>` are aliases.
  - `agy -c` / `agy --continue` resumes the latest session for the current workspace, using
    `cache/last_conversations.json`.
  - Histories are scoped to the launch directory, so run the command from the project dir.
  - Proposed template: `agy --conversation {id}`.
- **Desktop app and IDE sessions.**
  - The `/resume` picker's "Other" tab imports them into the CLI (`/resume` docs).
  - `agy acp` rejects other apps' sessions in `session/load` (CHANGELOG 1.5.20).
  - Whether `agy --conversation <app-id>` works is **not documented**.
  - Recommendation: offer resume only for sessions under `antigravity-cli/`. For the other roots, keep the
    "reopens in the app only" reason, worded as "open in the Antigravity app, or `/resume` → Other in `agy`".

## Read-only safety

- Live `.db` files are in WAL mode: there are `-wal` files, and `/resume` scans `.db-wal` (1.0.5). The CLI
  checkpoints the WAL on exit (CHANGELOG 1.1.26). The app and CLI may hold the file open concurrently.
- Opening with `?mode=ro` (as deveduar does) still needs the `-shm` file, and it can fail or touch the
  `-shm` on a read-only fixture.
- **Recommendation:** copy `<uuid>.db`, `-wal` and `-shm` into a temp dir and open the copy. Alternatively
  use `file:…?mode=ro&immutable=1`, accepting that WAL frames may be missed.
- Note: CHANGELOG 1.2.2 "Fixed deleted conversations being recreated as empty, schema-less SQLite database
  files when background queries reconnected". Tolerate empty `.db` files with no tables.
- JSONL and `.pb` are plain reads. JSONL may have a partial last line while being appended (CHANGELOG 1.5.26),
  so skip a trailing invalid line.

## Fixture plan

1. In a throwaway `HOME`, install `agy` (`curl -fsSL https://antigravity.google/cli/install.sh | bash`) and
   sign in with a test account or `GEMINI_API_KEY`.
2. In a scratch git repo, run two or three short sessions that produce every role:
   - a prompt
   - an agent reply with a code fence
   - a shell command (`ls`)
   - a file edit (the diff case)
   - a read-only tool call
3. Quit `agy` so the WAL is checkpointed.
4. Copy, for each session:
   - `conversations/<uuid>.db`
   - `brain/<uuid>/.system_generated/logs/transcript_full.jsonl`
   - `cache/last_conversations.json`
5. Scrub the copies:
   - Run aigrep redaction over the JSONL.
   - `VACUUM` the `.db`.
   - Grep both for the account email and tokens.
6. Commit the files under the adapter's fixtures, laid out as `antigravity-cli/` and `antigravity/` roots.
7. Add an empty schema-less `.db`, and a random-bytes `<uuid>.pb`, to test metadata-only handling and
   warnings. A real legacy `.pb` cannot be generated without the key, so that case is out of scope.

## Sources

Primary (Google):
- Antigravity CLI CHANGELOG: https://raw.githubusercontent.com/google-antigravity/antigravity-cli/main/CHANGELOG.md
  (1.0.4, 1.0.5, 1.5.15, 1.5.16, 1.5.19–1.5.28)
- `/resume` docs: https://antigravity.google/docs/cli/commands/resume.md
- Managing conversations: https://antigravity.google/docs/cli/conversations.md
- CLI reference: https://antigravity.google/docs/cli/reference.md
- Gemini CLI → Antigravity CLI migration: https://antigravity.google/docs/gcli-migration ;
  https://github.com/google-gemini/gemini-cli/discussions/27274
- Repo (docs only, no source): https://github.com/google-antigravity/antigravity-cli

Third-party (reverse engineering and community; treat as unverified):
- deveduar/antigravity-session-export (`src/db.py`, `src/legacy_pb.py`, `src/content.py`, `src/exporter.py`):
  https://github.com/deveduar/antigravity-session-export
- mehdawimohamed/antigravity-conversation-exporter (`export_chat.py`, Windows paths):
  https://github.com/mehdawimohamed/antigravity-conversation-exporter
- devboy-core layout notes: https://docs.rs/devboy-core/0.27.0/devboy_core/agents/antigravity/
- Forum threads (community posts, no Google staff answers):
  - IDE v2.6.0 root move: https://discuss.ai.google.dev/t/antigravity-ide-app-loading-conversation-of-antigravity-not-ide-conversations-why/197919
  - Windows `.pb` path: https://discuss.ai.google.dev/t/corrupted-conversation-file-causes-silent-chat-failure-history-loss/142054
  - `.pb` reported as encrypted: https://discuss.ai.google.dev/t/how-can-we-read-conversations-that-we-ve-had-with-our-antigravity-assistants-from-other-programs/134342
  - No path override: https://discuss.ai.google.dev/t/feature-request-configurable-path-for-gemini-antigravity-cli-brain/147404
- Sidebar index file: https://github.com/keisksw/antigravity-chat-recovery

## What aioptim's rules need

Added 2026-12-24 for ticket 20. **Not checked on a real session.** The numbers are second-hand, from codeburn
([notes](https://github.com/getagentseal/codeburn/blob/main/docs/providers/antigravity.md) and
`src/providers/antigravity.ts`) unless marked [exp], for antigravity-session-export. The tools are in Google's
[hooks page](https://antigravity.google/docs/cli/hooks.md). `#1.2` is field 2 in the message in field 1.

- **Tokens: recorded**, unlike what the tables above say. `gen_metadata(idx, data)` has a row per answer: `#1` the
  chat, `#2` the packed `steps.idx` it led to. In the chat: `#4` usage, `#9.4` when it was made, `#19` the model's id,
  `#21` the name people see, `#17` each attempt (`#2` usage, `#5` why it was tried again).
- **Usage** (`ModelUsageStats`): `#2` input without the cache, `#3` output (`#9` thinking + `#10` answer), `#4` cache
  write, `#5` cache read, `#11` response id. A fork repeats the response ids.
- **Steps:** `steps(idx, step_type, status, metadata, step_payload)`. Types: 14 prompt (`payload #19.2`, else `#19.1`),
  15 answer, 17 error (`payload #24.3`: `#2` name, `#7` code), 23 summary of the context (its usage in `metadata #9`,
  its model in `#24`). Status: 2 runs, 3 done, 6 canceled, 7 error, 9 waits for the user, 12 interrupted.
- **Times**, in `metadata`: `#1` created, `#32` started, `#7` answer finished, `#8` completed.
- **Tools**, in `metadata #4`: `#1` id, `#2` name, `#3` arguments as JSON, `#6` result [exp].
- **Results:** `payload #140.2`: `#1` text, `#6` an `Any` with a `RunCommand` (`#1` exit code, `#2` timed out). Older
  versions: `payload #28`, with `#4` or `#21.1` text, `#6` exit code, `#37` timed out.
- **Arguments** (Google): `read_file{Path, StartLine, EndLine, ByteOffset}`, `write_file{Path, Content}`,
  `edit_file{Path, Target, Replacement}`, `run_command{CommandLine, WaitMsBeforeAsync, IsDaemon}`,
  `call_mcp_tool{ServerName, ToolName, Arguments}`. The result of a command starts with `Command exited with code N.`.
  Older names: `view_file{AbsolutePath}`, `write_to_file` and `replace_file_content{TargetFile}`.
- **Conversation:** `trajectory_metadata_blob`: `#1.1` the folder's URI, `#5` the parent, `#8` what a subagent was
  started with (`#8.11` for a fork), `#16` a copy to compare models. `agy acp` keeps its folder in `<id>.meta` (`cwd`),
  in `~/.gemini/antigravity-acp/`.
