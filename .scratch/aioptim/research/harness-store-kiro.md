# Harness store: Kiro (`kir`)

Research for issue 17 (`.scratch/aigrep/issues/17-harness-store-kiro.md`). Date: 2026-12-10.
Covers the **Kiro IDE** (VS Code fork) and the **Kiro CLI** (`kiro-cli`, formerly Amazon Q Developer CLI).

## TL;DR

- Kiro has gone through **five on-disk generations**; three are current or common. The current
  one (`~/.kiro/sessions/<workspace-hash>/sess_<id>/session.json` + `messages.jsonl`) seems to be
  shared by **IDE 1.0 and CLI V3**. The IDE 1.0 export format matches it file for file.
- The CLI **can resume by id**: `kiro-cli chat --resume-id <SESSION_ID>`, run from the project
  folder. This **differs from `plan.md`**, which says resume is `none: "reopens in the IDE only"`. That is only
  true for IDE-created sessions.
- Recommendation: **one `kir` adapter covering both IDE and CLI**, support level **partial**. Use
  resume template `kiro-cli chat --resume-id {id}` for CLI-origin sessions; IDE-origin sessions have no resume
  ("reopens in the IDE only").
- Big caveat: Kiro officially says **not** to depend on the CLI V3 directory layout (use ACP
  `session/list` / `session/load` instead). Kiro CLI V2/V3 and the IDE are closed source. So the schema
  below comes from official export docs plus two independent third-party readers, not from the
  vendor's own source.

## Sources

Primary (vendor):
- [K1] Kiro CLI, Manage sessions: https://kiro.dev/docs/cli/chat/session-management/
- [K2] Kiro CLI, command reference: https://kiro.dev/docs/reference/cli-commands/
- [K3] Kiro CLI V3 migration guide: https://kiro.dev/docs/cli/v3/migration-guide/
- [K4] Kiro CLI V3 ACP migration: https://kiro.dev/docs/cli/v3/acp-migration/
- [K5] Kiro IDE, What's new in 1.0: https://kiro.dev/docs/ide/whats-new-v1/
- [K6] Kiro IDE, Chat export: https://kiro.dev/docs/ide/chat/chat-export/
- [K7] Kiro IDE changelog 1.0.52: https://kiro.dev/changelog/ide/1-0-52/
- [K8] Kiro CLI 2.21 changelog (session dashboard): https://kiro.dev/changelog/cli/2-21
- [K9] Kiro issue #5469 (IDE store size, path): https://github.com/kirodotdev/Kiro/issues/5469
- [Q1] Amazon Q Developer CLI source (the open-source predecessor of Kiro CLI 1.x), `aws/amazon-q-developer-cli`:
  `crates/chat-cli/src/database/mod.rs`, `.../database/sqlite_migrations/007_conversations_table.sql`,
  `crates/chat-cli/src/util/paths.rs` (branch `main`).

Secondary, but they are working readers of real stores (code, not prose):
- [T1] `kiro-cli-history` 0.4.1 (PyPI sdist, `kiro_cli_history/main.py`; co-authored by an
  amazon.com address). Reads all four CLI stores read-only. https://github.com/mxmehl/kiro-cli-history
- [T2] codeburn Kiro provider: `docs/providers/kiro.md` and `src/providers/kiro.ts` in
  https://github.com/getagentseal/codeburn. Reads the IDE and CLI stores.

No local Kiro store exists on this machine (`~/.kiro`, `~/.config/Kiro`, `~/.local/share/kiro-cli`,
`~/.local/share/amazon-q` all absent), so **nothing below was verified against a real store**.

## Store generations

| # | Writer | Location | Format | Evidence |
|---|---|---|---|---|
| A | **CLI V3** (3.x) and, it seems, **IDE 1.0** | `$KIRO_HOME/sessions/<workspace-hash>/sess_<id>/` (default `KIRO_HOME=~/.kiro`) | `session.json` + `messages.jsonl` (+ `sub-executions/*.jsonl`, `snapshots/`, `publish.cursor`) | T1 (calls it "CLI 3.0 format, current"), T2 (calls it "IDE v2 store"); K6 export zip has the same files; K2 says `KIRO_HOME` covers sessions |
| B | **CLI 2.x** "classic" mode | `$KIRO_HOME/sessions/cli/<id>.json` + `<id>.jsonl` | JSON metadata + JSONL events | K4 ("CLI v2: Read `~/.kiro/sessions/cli/`"), T1, T2 |
| C | **CLI 2.x** TUI mode | `<data_local_dir>/kiro-cli/data.sqlite3`, table `conversations_v2` | SQLite, JSON blob per row | T1 only |
| D | **CLI 1.x** (Q CLI rebrand, ~Nov–Dec 2025 per T1) | same DB, table `conversations` | SQLite `key TEXT PRIMARY KEY` = cwd path, `value TEXT` = JSON `ConversationState` | Q1 (schema, keyed by path); T1 |
| E | **IDE 0.x** (legacy, pre-1.0) | `<vscode user dir>/Kiro/User/globalStorage/kiro.kiroagent/` | `<32-hex workspace-hash>/<exec-id>.chat` JSON; later `workspace-sessions/<base64url(path)>/<uuid>.json` + `sessions.json` | K9 (macOS path), T2; K5 says 1.0 "uses a new session storage format" and 0.x sessions need a per-session **Migrate** |

### Paths per OS

- **A/B (`~/.kiro`)**: macOS/Linux `~/.kiro/sessions/...`; `KIRO_HOME` overrides it (K2: "Override the
  global Kiro directory …", which covers "sessions, settings, and other V3 agent state"; T2 honours it).
  Windows: probably `%USERPROFILE%\.kiro\sessions`. **Sources are silent** about Windows here.
- **C/D (`data.sqlite3`)**: Q1 builds the path from `dirs::data_local_dir()/amazon-q/data.sqlite3`. Kiro renamed the
  folder to `kiro-cli` (T1). That gives macOS `~/Library/Application Support/kiro-cli/data.sqlite3` and Linux
  `$XDG_DATA_HOME` or `~/.local/share/kiro-cli/data.sqlite3`. For Windows, `dirs::data_local_dir()` gives `%LOCALAPPDATA%\kiro-cli`,
  but T1's docstring says `%APPDATA%`. **Not verified.** Also probe the old `amazon-q/` folder name.
- **E (IDE globalStorage)**: macOS `~/Library/Application Support/Kiro/User/globalStorage/kiro.kiroagent`
  (K9 writes it as lowercase `kiro`; macOS is case-insensitive), Linux `~/.config/Kiro/...`, and remote dev boxes
  `~/.kiro-server/data/User/globalStorage/kiro.kiroagent`. Windows `%APPDATA%\Kiro\User\globalStorage\kiro.kiroagent` (T2).
- **WSL**: Kiro IDE on Windows writes to the Windows profile, so scan `/mnt/c/Users/<u>/AppData/Roaming/Kiro/...`
  and `/mnt/c/Users/<u>/.kiro/sessions`. The CLI inside WSL writes to the Linux `~/.kiro`. Sources are
  silent about WSL storage. K2 mentions WSL only for login.
- **Project-local stores**: none found. `.kiro/` in a project holds steering, specs and hooks, not sessions.

## Format and schema

### A: `sess_<id>/` (CLI V3 / IDE 1.0)

- `session.json`: `id`, `title`, `modelId`, `workspacePaths` (array), `createdAt`, `lastModifiedAt` (ISO) (T1, T2).
  K6: "session metadata such as agent name, model, and timestamps."
- `messages.jsonl`: one event per line, `{ id, timestamp, payload: { type, ... } }` (T2). Observed
  `payload.type` values are `user`, `assistant` (text in `payload.content`), `turn_start`, `turn_end`,
  `tool_call`, `tool_result`, `usage_summary` (T1, T2; T2 does not say the list is complete).
- `sub-executions/*.jsonl`: sub-agent runs (K6).
- `<workspace-hash>`: how it is derived is **not documented**. Use `workspacePaths[0]` for the project.
- No schema-version marker is documented. K4 says the layout is not a public contract.

### B: `sessions/cli/<id>.json` + `.jsonl` (CLI 2.x)

- `.json`: `session_id`, `title`, `cwd`, `created_at`, `updated_at`,
  `session_state.conversation_metadata.user_turn_metadatas[].metering_usage` (T1). T2 reads
  `meta.cwd`.
- `.jsonl`: `{ version, kind, data }` (T2). `kind` ∈ `Prompt`, `AssistantMessage`, `ToolResults`,
  `Clear` (T2). Text is in `data.content[]` blocks `{kind:"text", data:"…"}` (T1).
- K1: "CLI 2.x uses JSON session files".

### C/D: SQLite

- D: `conversations(key TEXT PRIMARY KEY, value TEXT)` (Q1 migration 007). The key is the **cwd path string**
  (`set_conversation_by_path`, Q1). There is **one conversation per directory**; a newer one overwrites the older.
  The value is a JSON `ConversationState` with `conversation_id` and `history[]` (each entry has a user prompt and an `assistant`
  reply). There are no timestamps (T1).
- C: `conversations_v2(key, conversation_id, value, created_at, updated_at)` with ms-epoch timestamps.
  The value has the same `history[]` shape (T1 only, **no vendor source**).
- `history[]` entry internals (tool uses, tool results) follow Q CLI's `ConversationState`, which is in Q1's
  `crates/chat-cli/src/cli/chat/conversation.rs`. It was not studied in depth here.

## Fields aigrep needs

| Field | A (V3/IDE 1.0) | B (CLI 2.x) | C/D (SQLite) | E (IDE 0.x) |
|---|---|---|---|---|
| session id | `session.json.id` | `session_id` | `conversation_id` | exec/session uuid |
| project | `workspacePaths[0]` (multi-root: array) | `cwd` | row `key` | `workspace.json` or base64 dir name (T2) |
| orphan | `!exists(project)` | same | same | same |
| git branch | **silent** (not seen in any source) | silent | silent | silent |
| model | `modelId` | silent (maybe in session_state) | silent | `kiro-auto` fallback (T2) |
| timestamps | `createdAt`/`lastModifiedAt`, per-event `timestamp` | `created_at`/`updated_at` | v2: `created_at`/`updated_at` ms; v1: none | silent |
| roles | `user`→User, `assistant`→Agent, `tool_call`/`tool_result`→Tool | `Prompt`→User, `AssistantMessage`→Agent, `ToolResults`→Tool | history prompt/assistant | messages in `chat` / `context.messages` |
| shell / diff / code | **silent**: derive Shell from tool name (e.g. shell/execute tool), Diff from write/edit tools, Code from fenced blocks in agent text | same | same | same |
| files touched | from tool-call args (not documented) | same | same | same |

Duration = `lastModifiedAt − createdAt` (or first/last event timestamp).

## Resume

- **CLI**: `kiro-cli chat --resume-id <SESSION_ID>` resumes "a specific local or cloud session by
  its ID" (K1, K2). Also `--resume`/`-r` ("previous conversation from this directory") and
  `--resume-picker` (K2). Sessions are "keyed by directory path" (K1), so **run it from the project folder**.
  The V2/V3 split matters: in 3.x, `--resume-id` with a **V2 id stays on V2 unless `--v3`** is passed
  (K3). A V3 resume of a V2 session makes a V3 copy (K3). "V2 cannot open a V3 session" (K3).
  T1 uses exactly `cd <cwd> && kiro-cli chat --resume-id <id>`.
- **Legacy D (1.x)**: there is no per-id resume, only `kiro-cli chat --resume` from the key directory (it keeps one
  conversation per dir, Q1). Use the template `kiro-cli chat --resume` for D rows.
- **IDE**: no CLI or URL command opens a session by id. **Sources are silent**; K5 and K6 describe only the
  in-IDE session list. Keep the reason "reopens in the IDE only". Whether CLI V3 `--resume-id` accepts an
  **IDE-created** `sess_` id in the shared store is **unverified**. Test it on a real machine before
  offering it.
- Telling the origin apart: sources are silent on a field. Possible heuristics are a `session.json` agent/client field, or
  whether `kiro-cli chat --list-sessions` (run in the project dir, K2) lists the id. Needs a real store.

**Correction to `plan.md`** (`kir | … | partial | none: "reopens in the IDE only"`): resume should
be `kiro-cli chat --resume-id {id}` for CLI sessions and `none: "reopens in the IDE only"` for IDE sessions. That
means `AdapterInfo.resume` must be decided **per session**, not per harness.
**Correction to the mock** (`Main.dc.html` `kir.store:'~/.kiro/sessions'`, `res:null`): the store path is
right for A/B, but it leaves out the SQLite and IDE-globalStorage stores, and `res` should not be null for CLI sessions.

## Read-only safety

- A/B are plain files. Kiro auto-saves "on every conversation turn" (K1), so the last line of a `.jsonl` file may be
  partial while it is being written. Skip unparsable tail lines. Open with read-only file handles and never create
  files in the store. Kiro sets owner-only permissions (K1), so aigrep must run as the same user.
- C/D SQLite: Q1 sets no `journal_mode` pragma (default rollback journal; WAL usage by Kiro 2.x is
  **unknown**, since it is closed source). Open with `file:…?mode=ro` (as T1 does). If the DB is in WAL mode and
  locked, fall back to copying `data.sqlite3` (+ `-wal`) to a temp dir. Avoid `immutable=1` while Kiro runs.
- K1: "Sessions can only be active in one process at a time". The locking mechanism is not documented.
  Readers do not take that lock.
- IDE 0.x stores can reach many GB (13 GB in K9). Stream them and cap per-file size.

## Support level

Recommend **partial**, the same as `plan.md`, and **one `kir` adapter for both IDE and CLI**:
- For: IDE 1.0 and CLI V3 appear to share store A; one product family; one HarnessId already exists.
- Against full: there is no vendor-documented on-disk schema, and K4 explicitly says not to depend on the V3 layout. There are
  five generations, there is no git branch, roles beyond user/agent/tool must be inferred, and IDE sessions have no resume.
- Order of work: A (current) → B → C/D → E (legacy IDE 0.x; could stay experimental, and users may have
  migrated them per K5).
- Alternative worth noting: the vendor-sanctioned path is ACP (`kiro-cli acp`, JSON-RPC `session/list` /
  `session/load`, K4). It is stable, but it means running the harness, so it is not a passive store read.

## Fixture plan

No local store exists here, so fixtures must be **hand-written from the shapes above** and later replaced
with real captures:
1. On a machine with Kiro CLI 3.x: in a throwaway git repo, run one `kiro-cli chat` session that does a
   prompt, a shell command (tool call + output), a file edit (diff), and an answer with a fenced code block. Exit, and note the
   printed id (K1).
2. Run the same session in the Kiro IDE 1.0, plus `/chat save` (CLI, V3 zip) and IDE **Export** (K6 zip).
   The export zips give the A layout without having to copy the live store.
3. Copy `~/.kiro/sessions/<hash>/sess_<id>/` and `~/.kiro/sessions/cli/<id>.{json,jsonl}`
   (if `--v2` is used). Build a tiny `data.sqlite3` with only `conversations` / `conversations_v2` (no
   `auth_kv` / `state` tables, which hold credentials, Q1).
4. Scrub: replace home paths with `/home/user`, strip `metering_usage`/credentials/account ids, and truncate tool output.
   Commit under `crates/ai-adapters/tests/fixtures/kir/{v3,cli2,sqlite,ide0}/`.

## Open questions (needs a real store)

- Windows and WSL paths for `~/.kiro` and `kiro-cli` data dir; `%APPDATA%` vs `%LOCALAPPDATA%`.
- Whether IDE 1.0 really writes to `~/.kiro/sessions/<hash>/` (T2 says yes; no vendor statement), and
  how to tell IDE-origin from CLI-origin sessions.
- `<workspace-hash>` derivation; the full `payload.type` set; whether git branch is recorded anywhere.
- Whether CLI V3 can `--resume-id` an IDE session.

## What aioptim's rules need

Added 2026-12-24 for ticket 21. **Not checked on a real session.** Sources: the open predecessor of the
command line, [`aws/amazon-q-developer-cli`](https://github.com/aws/amazon-q-developer-cli) (`15cc8f3`,
primary for the database); and tools that read real sessions:
[`getagentseal/codeburn`](https://github.com/getagentseal/codeburn) (`1abd53d`, `docs/providers/kiro.md`,
`src/providers/kiro.ts`), [`kenn-io/agentsview`](https://github.com/kenn-io/agentsview) (`5503b1a`,
`internal/parser/kiro*.go`) and [`mxmehl/kiro-cli-history`](https://github.com/mxmehl/kiro-cli-history) (`950ba9b`).

- **Tokens.** None. The usage records count **credits**: `usage_summary.promptTurnSummaries[]` has `unit`
  `credit`, `usage` and `usedTools` in store A, and `metering_usage[]` has `value` and `unit` `credit` in B. The
  `RequestMetadata` of C and D has times, sizes and a model, and no tokens. So Kiro stays in the behaviour tier.
- **A.** A line is `{id, timestamp, payload}`, with the time as text or in milliseconds. `payload.type` is `user`,
  `assistant`, `turn_start`, `turn_end`, `tool_call` (`toolName`, `toolCallId`, `args`), `tool_result` (`toolCallId`,
  `content`, `success`), `sub_agent_start` (`subSessionId`, `subAgentName`), `sub_agent_complete` (`status`, `response`,
  `errorMessage`), `usage_summary` or `session_metadata`. Record ids repeat, so they can't tell a copy.
  A subagent's own messages are in `sub-executions/<subSessionId>.jsonl`.
- **B.** `AssistantMessage` has blocks `toolUse` (`toolUseId`, `name`, `input`), and `ToolResults` has blocks
  `toolResult` (`toolUseId`, `content`, `status` `success` or `error`). Only a `Prompt` has a time.
- **C and D.** Each entry of `history` has `user.content` (`Prompt`, `ToolUseResults` or `CancelledToolUses`),
  `assistant` (`Response` or `ToolUse`) and `request_metadata`.
- **Tools.** C and D: `fs_read` with `operations` (`mode` `Line`, `Directory`, `Search` or `Image`; `start_line` and
  `end_line`, negative from the end), `fs_write` with `old_str` and `new_str`, `execute_bash`. The newer
  `crates/agent` of the same source has the names of B: `read` with `offset` (lines to skip) and `limit`, `write` with
  `oldStr` and `newStr`, `shell`. A shell result is JSON with `exit_status`, `stdout` and `stderr`: a status other than 0
  is a failed command, though the tool itself succeeded.
- **Refused.** The result starts with `Tool use was cancelled`, `was denied` or `was rejected`.
- **Times.** Nothing says how long the user took to allow a tool, so no tool gets a duration.
- **Add-ons.** Not read.

Not read at all: store E (version 0 of the editor). Its tools are barely described, and Kiro offers to migrate
its sessions to A.

To check on a real session: the tool names and the keys of `args` in A (only `path` was seen in a reader's test, and
the rest is taken from B); whether a shell command that fails has `success` false in A; that B has the shapes of
`crates/agent`; what a compaction leaves in each store; and where the database is on Windows.
