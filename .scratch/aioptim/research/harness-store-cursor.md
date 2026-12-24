# Harness store: Cursor (`cur`)

Research for ticket `15-harness-store-cursor`. Checked 2026-12-10. No Cursor store exists on the
research machine, so nothing here comes from a local store. The parsing details come from source code and
vendor forum replies.

## Read this first: Cursor is now "Grok Build"

- On 2026-11-30 SpaceXSI announced that "Cursor becomes the Grok Build desktop app". The Grok Build
  TUI (`grok`) is now its "companion terminal product". The announcement also says "Command-line and API
  automations calling `agent` will keep working as written."
  ([announcement](https://grok.com/news/cursor-is-now-grok-build))
- `cursor.com/docs` and `docs.cursor.com/*` now return a 308 redirect to `docs.grok.com/build`, so the
  old Cursor CLI reference pages can no longer be fetched. web.archive.org was also unreachable from the
  research tool. Grok Build's CLI reference and sessions page describe only `grok`. They never mention
  Cursor, `~/.cursor`, `agent` or `cursor-agent`
  ([CLI reference](https://docs.grok.com/build/cli/reference.md),
  [sessions](https://docs.grok.com/build/features/sessions.md)).
- **The stores did not move.** Staff reply, 2026-12-10: "Grok Build is the same app as Cursor, updated in
  place … `~/.config/Cursor` and `~/.cursor` hold its live settings, extensions and chat data … We kept
  these paths on purpose." ([forum 180404](https://forum.cursor.com/t/180404))
- Effect on aigrep: `cur` keeps reading the Cursor paths below. `grk` (`~/.grok`, the `grok` TUI) is a
  **separate store** and stays a separate adapter. Cursor-desktop sessions created after the rename still
  land in the `cur` stores, so `cur`'s display name could become "Cursor / Grok Build desktop". That
  naming call belongs to the `grk` ticket's owner too.

## Store locations

The Cursor desktop app keeps **three** session stores, and the `agent` CLI keeps a fourth. They don't
share session ids across the IDE and CLI surfaces. They don't sync with each other either.

| # | Store | Written by | Format |
|---|---|---|---|
| A | `~/.cursor/projects/<slug>/agent-transcripts/` | IDE agent chats (Composer 2 and later); the CLI too, per codeburn | JSONL (legacy: `.txt`) |
| B | `<UserDir>/globalStorage/state.vscdb`, table `cursorDiskKV` | IDE (classic Agents pane and editor sidebar) | SQLite KV, JSON values |
| C | `<UserDir>/workspaceStorage/<hash>/{workspace.json,state.vscdb}` | IDE | Maps composer ids to the project folder |
| D | `~/.cursor/chats/<dirhash>/<agentId>/store.db` (plus `~/.cursor/acp-sessions/<id>/store.db`) | `agent` / `cursor-agent` CLI and ACP | SQLite: `meta` + `blobs` (JSON plus protobuf) |

`<UserDir>` per OS
([aikill research](https://github.com/tinesoft/aikill/blob/develop/.scratch/aikill/research/agent-path-cursor.md),
[codeburn `cursor.md`](https://raw.githubusercontent.com/getagentseal/codeburn/main/docs/providers/cursor.md),
[forum 177244](https://forum.cursor.com/t/177244)):
- macOS: `~/Library/Application Support/Cursor/User/`
- Linux: `$XDG_CONFIG_HOME/Cursor/User/`, falling back to `~/.config/Cursor/User/`
- Windows: `%APPDATA%\Cursor\User\`. `AppData\Local\Cursor` is a legacy location (aikill).

`~/.cursor` is `%USERPROFILE%\.cursor` on Windows (aikill;
[forum 180210](https://forum.cursor.com/t/180210) shows `C:\Users\yk\.cursor\projects\*\agent-transcripts\**\*.jsonl`).

**WSL.** From inside WSL, read the Windows-side stores at `/mnt/c/Users/<u>/.cursor/` and
`/mnt/c/Users/<u>/AppData/Roaming/Cursor/User/`. Chats from WSL workspaces live in the *Windows* store,
and their folder URI looks like `vscode-remote://wsl+ubuntu/home/oleg/project1/b2b`
([forum 179694](https://forum.cursor.com/t/179694)). Map that URI back to `/home/oleg/project1/b2b` so the
project path and orphan check work. An `agent` CLI installed inside the distro writes the Linux-side
`~/.cursor`.

**Env-var overrides.** None are documented for the IDE. `CURSOR_CONFIG_DIR` appears in a CLI repro posted
to the forum, and staff left it unchallenged ([forum 162955](https://forum.cursor.com/t/162955)). No source
says whether it also moves `chats/`. Treat it as a possible CLI root override, unverified.

**Project-local stores.** None. Project `.cursor/` holds rules, MCP and ignore config only (aikill).

**New "Molten" Agents Window (3.32.5 and later, forced on some accounts from 2026-12-01).** It imports old
chats into a new local store, run by a "local agent service" or "daemon" with "spool" files and a
`conversation-search.db` search index ([forum 179935](https://forum.cursor.com/t/179935),
[179777](https://forum.cursor.com/t/179777), [180210](https://forum.cursor.com/t/180210)). **Sources are
silent on where this store lives and what format it uses.** It doesn't support WSL yet
([179739](https://forum.cursor.com/t/179739)). Agent transcripts (store A) were still being written after
the switch: forum 180210 shows a 2026-12-07 transcript on 3.33. Staff call `conversation-search.db` "just a
search index" ([165794](https://forum.cursor.com/t/165794)).

## Format and schema

### A. Agent transcripts (recommended primary source)

- Layout is flat `<id>.jsonl` or nested `<id>/<id>.jsonl`. Subagents live in `<id>/subagents/*.jsonl`.
  Legacy transcripts are free-text `.txt` files. Sidecar files sit at `projects/*/agent-tools/*.txt`
  ([vibe-replay, 2026-03-27](https://vibe-replay.com/blog/cursor-local-storage/),
  [codeburn `cursor-agent.md`](https://raw.githubusercontent.com/getagentseal/codeburn/main/docs/providers/cursor-agent.md),
  [kaizen `cursor.rs`](https://docs.rs/kaizen-cli/0.1.13/src/kaizen/collect/tail/cursor.rs.html)).
- **The transcript id equals the IDE composer id**, so A and B can be joined (codeburn
  `src/providers/cursor-agent.ts`: "Their ids match").
- Each line looks like `{"role":"user"|"assistant","message":{"content":[{"type":"text","text":…} |
  {"type":"tool_use","name":…,"input":…}]}}` (codeburn `cursor-agent.ts` L274–306; kaizen).
- The content, per a staff reply: "your messages, the assistant's text responses, and tool call inputs
  (tool name + arguments). They intentionally do not include tool call outputs." Redacted thinking appears
  as `[REDACTED]` ([forum 157311](https://forum.cursor.com/t/157311)). Staff also call transcripts "full
  turns, plain JSONL, independent of the DB" ([165794](https://forum.cursor.com/t/165794)).
- What's missing ([forum 166592](https://forum.cursor.com/t/166592), a user report): no per-row
  timestamps, no model on rows, no tool results, no message or tool-call ids.
- Timestamp workaround: each user prompt embeds
  `<timestamp>Thursday, Sep 3, 2026, 6:52 AM (UTC-7)</timestamp>`, which gives minute precision
  (codeburn `PROMPT_TIMESTAMP`). Prompts are also wrapped in `<user_query>` and
  `<open_and_recently_viewed_files>` (vibe-replay). Strip these wrappers before display.
- There is no schema version marker. Tell the formats apart by shape: `.txt` versus `.jsonl`, and flat
  versus nested.
- **`<slug>`** comes from the workspace path with every run of non-alphanumeric characters replaced by
  `-` (codeburn: "dash-joined projects/ directory name", `replace(/[^A-Za-z0-9]+/g,'-')`). Observed
  examples: `home-haok-source-DualPipe`, and `d-Code-Vue-IBMS` for `D:\Code\Vue\IBMS`
  ([162757](https://forum.cursor.com/t/162757), [180210](https://forum.cursor.com/t/180210)). The mapping
  is **lossy** (`my-app` and `my/app` collide). The slug alone cannot recover the project.

### B. `globalStorage/state.vscdb`

This is VS Code's SQLite storage plus a Cursor table. There is no official schema. Everything below is
reverse-engineered.
- `ItemTable(key TEXT UNIQUE, value BLOB)` comes from VS Code
  ([`storage.ts`](https://github.com/microsoft/vscode/blob/main/src/vs/base/parts/storage/node/storage.ts)).
- `cursorDiskKV(key, value)` holds JSON values under these keys:
  - `composerData:<composerId>`: the session header. Fields include `_v` (3 for the modern format),
    `name`, `isAgentic`, and `fullConversationHeadersOnly[]` with `{bubbleId, type, serverBubbleId?}`.
    Legacy rows have no `_v` and inline `conversation[]`
    ([cursor-chat-history-mcp research](https://raw.githubusercontent.com/vltansky/cursor-chat-history-mcp/main/docs/research.md), vibe-replay).
  - `bubbleId:<composerId>:<bubbleId>`: one message. Fields include `type` (1 = user, 2 = assistant),
    `text`, `createdAt`, `modelInfo.modelName`, `tokenCount{inputTokens,outputTokens}`, `requestId`,
    `codeBlocks`, `toolFormerData{name,params,result,userDecision}`, `relevantFiles`,
    `recentlyViewedFiles`, `thinkingDurationMs` and `errorDetails`
    ([codeburn `cursor.ts` `BUBBLE_QUERY_BASE`](https://raw.githubusercontent.com/getagentseal/codeburn/main/src/providers/cursor.ts), vibe-replay).
  - Other keys: `agentKv:blob:*` (content-addressed `{role, content, providerOptions.cursor.*}`, plus
    non-JSON blobs), `checkpointId:*`, `messageRequestContext:*` and `codeBlockDiff:*`.
- Order bubbles by `fullConversationHeadersOnly`, not by key.
- The file can reach tens of GB (30–97 GB reports, [170508](https://forum.cursor.com/t/170508)). Query
  narrowly and never full-scan `agentKv`.
- Checkpoint diffs live under `globalStorage/anysphere.cursor-commits/checkpoints/<id>/` as
  `metadata.json`, `diffs/` and `files/` (vibe-replay). These are a possible source for the `diff` role.

### C. `workspaceStorage`

`workspace.json` holds a `folder` (or `workspace`) URI. In that workspace's `state.vscdb`, `ItemTable` key
`composer.composerData` (renamed `composer.composerHeaders` in newer builds) lists
`{allComposers:[{composerId}]}`. Together they give **composerId → project folder**, the reliable project
link (codeburn `cursor.ts` L104–240). The directory hash is `MD5(path + round(birthtimeMs))`
([cursor-helper `workspace.rs`](https://docs.rs/crate/cursor-helper/latest/source/src/cursor/workspace.rs)).
Don't rely on it.

### D. CLI `store.db`

- `meta` has one row, key `'0'`, whose value is hex-encoded JSON:
  `{agentId, latestRootBlobId, name, mode, createdAt, lastUsedModel}`
  ([xurl-core `cursor.rs`](https://docs.rs/xurl-core/0.0.27/src/xurl_core/provider/cursor.rs.html), vibe-replay).
- `blobs(id, data)`: blobs that start with `{` are JSON messages `{role, content}`, where `content` is a
  string or `[{type:text|file|image|reasoning|tool-call…}]`. The other blobs are protobuf "roots": field 1
  repeats 32-byte message blob ids in order, field 9 is the workspace URI, and field 26 is a ms timestamp.
  Merge all roots in rowid order, because the latest root drops summarized messages (codeburn
  `readStoreMessages`). Skip `providerOptions.cursor.isSummary` messages (xurl-core).
- `<dirhash>` is not documented. Nobody interprets it; take the project from root field 9. Staff confirm
  history is "tied to the workspace path" ([162955](https://forum.cursor.com/t/162955)).

## Fields aigrep needs

| Field | Source | Notes |
|---|---|---|
| session id | A: file stem; B: composerId (same); D: `meta.agentId` | |
| project | C mapping for IDE; D root field 9 / `cwd`; else heuristic slug match | slug is lossy |
| orphan | `!exists(project)` once project is known; unknown when only the slug is known | `vscode-remote://` URIs can't be stat'ed from the host except WSL via mapping |
| branch | **none per session.** `ai-tracking/ai-code-tracking.db` `scored_commits.branchName` and checkpoint `deduplicatedGitInfos` are indirect | sources silent on a per-session branch |
| model | B `bubble.modelInfo.modelName`; D `meta.lastUsedModel`; A none | the mock's `cursor-agent` is not a model |
| started / duration | B bubble `createdAt` min/max; A `<timestamp>` tags + file mtime; D `meta.createdAt`, root field 26 | A alone: minute precision |
| role user / agent | A `role`; B `type` 1/2; D `role` | |
| role tool | A `tool_use` (inputs only); B `toolFormerData` (has `result`) | |
| role shell | tool_use whose name is the terminal tool. **Exact tool names not documented**: derive from fixtures | output only in B `toolFormerData.result` |
| role diff | edit tool inputs; B `codeBlockDiff:*`; checkpoints | |
| role code | fenced blocks in assistant text; B `codeBlocks` | |
| files touched | tool inputs (paths); B `relevantFiles` | |

## Resume

- **IDE sessions (A, B): there is no resume command.** No CLI flag or deep link reopens a composer by id
  (sources are silent on any). Staff point to opening the folder and running "Show Chat History"
  ([179739](https://forum.cursor.com/t/179739)), or to starting a new chat that reads the `.jsonl`
  ([180210](https://forum.cursor.com/t/180210)). Passing an IDE id to the CLI's `--resume` "does not load
  that IDE conversation" and "can also rewrite/clobber" its transcript; staff agree there is "no IDE to
  CLI bridge for `--resume`" ([165486](https://forum.cursor.com/t/165486)). **aigrep must never pass IDE
  ids to `agent --resume`.** `plan.md`'s "reopens in the editor only" holds for these sessions.
- **CLI sessions (D): resumable.** Run `agent --resume={id}` from the project dir. `cursor-agent` is the
  older binary name, used in 2026-07 posts. A staff reply on 2026-10-20 suggests `agent ls` and
  `agent --resume="chat-id"` ([165486](https://forum.cursor.com/t/165486)). Other options:
  `agent resume` (latest) and `--continue`, an alias of `--resume=-1`. The official reference page is
  gone (redirects); the flags come from search snippets of it and from forum posts. History "is tied to
  the workspace path": resume from the original project dir, or pass `--workspace <project>`
  ([162955](https://forum.cursor.com/t/162955)). Recommended template:
  `agent --resume {id} --workspace {project}`. `agent` still works after the rename, per the
  announcement.

## Read-only safety

- `state.vscdb` runs in **WAL** mode: users list `state.vscdb-wal` and `-shm` next to it
  ([180210](https://forum.cursor.com/t/180210), [177044](https://forum.cursor.com/t/177044)). VS Code only
  turns on WAL on request (`useWAL` in `storage.ts`). Cursor evidently does. It is held open for the whole
  time Cursor runs.
- A WAL database opened `?mode=ro` still needs the `-shm` file, and can need to create it. Recommended:
  open with `SQLITE_OPEN_READONLY` and `PRAGMA query_only=1`. If that fails because the directory is
  read-only, or to be safe, copy `db`, `-wal` and `-shm` into aigrep's cache and open the copy. Never use
  `immutable=1` on the live file: it ignores the WAL and returns stale data. Data shows up in
  `state.vscdb` late, after it appears on screen ([177169](https://forum.cursor.com/t/177169)). Readers
  must tolerate partial sessions.
- Staff warn the schema "changes across versions" and say never to write to it
  ([162757](https://forum.cursor.com/t/162757)).
- `store.db`: journal mode not documented. Use the same read-only open or copy approach.
- JSONL transcripts are appended in place. Read them line-tolerantly and ignore a truncated last line.

## Support level

The evidence backs **partial** (◐), matching `plan.md`, but the reasons differ from the plan's:
- Full text of user and agent turns plus tool inputs is reliably available (A). Tool **outputs**,
  per-message timestamps and the model need B, which is huge, undocumented, version-unstable and may
  stop being written once the Molten store takes over.
- Branch is unavailable. Store A gives project only through a lossy slug.
- The `agent` CLI sub-source (D) needs a protobuf walk. It can be added as a second source in the same
  adapter.

**Recommendation.** One `cur` adapter with sources A (primary), B+C (enrichment and project mapping) and
D (CLI). Keep D in the same adapter: same vendor, same `~/.cursor` root, same `agent-transcripts`. Tag
each session with its surface (`ide` | `cli`) because resume differs. Mark the Molten store
*unsupported/unknown* with an adapter warning until its location is known.

## Where this differs from `plan.md` / `Main.dc.html`

1. **Store path.** The mock shows only `~/Library/…/Cursor/User/globalStorage`, and the plan says
   "SQLite `state.vscdb`". The primary store should be `~/.cursor/projects/*/agent-transcripts/*.jsonl`,
   with `state.vscdb` (plus `workspaceStorage`) as enrichment, plus `~/.cursor/chats/*/*/store.db` for the
   CLI.
2. **Resume.** "none" is right for IDE sessions, but **CLI sessions resume** with
   `agent --resume {id} --workspace {project}`. `AdapterInfo.resume` is per adapter and so can't express
   this. It needs a per-session (or per-source) resume override.
3. **Model.** The mock uses `model:'cursor-agent'`. That is a binary name, not a model. Real values look
   like `claude-4.5-sonnet-thinking` or `default`/`auto`.
4. **Branch.** The mock shows `br:'feat/offline-queue'`. Cursor stores no per-session branch, so expect
   `None`.
5. **Name.** The harness is now branded Grok Build (desktop), while `grk` is the Grok Build TUI with a
   separate `~/.grok` store.

## Fixture plan

No Cursor install was available, so fixtures must be **hand-written synthetic files** that match the
shapes above. Later, replace or extend them with scrubbed captures from a machine that has Cursor 3.33 and
the `agent` CLI.
- `fixtures/cur/.cursor/projects/home-dev-code-mobile-app/agent-transcripts/<uuid1>.jsonl` (flat) and
  `<uuid2>/<uuid2>.jsonl` (nested, with `subagents/<uuid3>.jsonl`). Cover a user prompt with
  `<timestamp>` and `<user_query>`, assistant text with a fenced code block, a `tool_use` for a file edit
  (diff), one for the terminal (shell), one for a read (tool), and `[REDACTED]` thinking.
- One legacy `.txt` transcript.
- A tiny `state.vscdb` built by a script. Its `cursorDiskKV` holds `composerData:<uuid1>` (`_v:3`) and
  four `bubbleId:` rows with `createdAt`, `modelInfo`, `codeBlocks` and `toolFormerData.result`. Pair it
  with a `workspaceStorage/abc/{workspace.json,state.vscdb}` that maps `<uuid1>` to a folder that doesn't
  exist (orphan case), and a second workspace with a `vscode-remote://wsl+…` URI.
- A tiny `chats/<h>/<uuid4>/store.db` built by script: a hex JSON `meta`, two JSON message blobs, and one
  protobuf root (fields 1, 9, 26).
- How to capture real samples: run `agent -p "…" --output-format json` in a throwaway repo, copy
  `~/.cursor/chats/<h>/<id>` and the matching transcript, run the redaction pass, and keep the result only
  if it holds no secrets.

## What aioptim's rules need

Added 2026-12-24 for ticket 17. Cursor is closed source and there was no store to look at: **everything
here is second-hand**, from tools and notes that read real stores, and **not checked on a real session**.

Sources: codeburn ([`cursor.ts`](https://github.com/getagentseal/codeburn/blob/main/src/providers/cursor.ts),
`cursor-agent.ts`, `agent-host-session.ts`), doubleagent
([`research/cursor.md`](https://github.com/seanthegeek/doubleagent/blob/main/research/cursor.md), 3.24 to
3.26 on three systems), txcript
([`cursor-desktop.md`](https://github.com/skillsynchq/txcript/blob/main/docs/formats/cursor-desktop.md)),
SpecStory
([`CURSORIDE-FORMAT.md`](https://github.com/specstoryai/getspecstory/blob/main/specstory-cli/pkg/providers/cursoride/CURSORIDE-FORMAT.md))
and Sessionport
([`cursor-toolformer.md`](https://github.com/LyaQanYi/Sessionport/blob/main/research/cursor-toolformer.md)).

**The "Molten" store above is found.** Since the app was renamed, new chats go to
`~/.grok/agent-host-daemon/sessions/<id>/` (before: `~/.cursor-agents`, `~/.molten-glass`; also under
`backends/*` and `hosts/*` inside those), with `meta.json` and `session.sqlite`. `state.vscdb` gets none
of them. Older chats were copied there under the same id, and `ItemTable` then has
`agentHost:legacyMigration{migratedAtMs}`: aioptim reads what came before that from `state.vscdb`.

Editor (`state.vscdb`):

- **Tokens.** `tokenCount{inputTokens, outputTokens}` on a bubble. Versions of 2026 mostly write zeros; one
  note shows real numbers on 3.17. Whether the input has the cached tokens in it isn't known. The
  context meter in `composerData` isn't what was billed, so aioptim leaves it out.
- **Calls.** Nothing says which bubbles one response gave. Tools with nothing between them count as one call.
- **Order.** `fullConversationHeadersOnly`, or since 3.26 `composerConvHeaders:<id>:<chunk>`.
- **Project.** `workspaceIdentifier.uri.fsPath` or `trackedGitRepos[0].repoPath`; else the `workspaceId` in
  the table `composerHeaders`, which leads to a `workspace.json`.
- **Tools.** `toolFormerData{name, params, rawArgs, result, status, additionalData}`, the first three JSON in
  a string. A shell result has `{output, exitCode, rejected}`, a read `{contents, totalLinesInFile}`, an edit
  the hashes of the file before and after. A search only keeps its counts, in `additionalData`.
- **Refused.** `additionalData.status: "rejected"`, `userDecision: "rejected"` or `status: "cancelled"`. The
  last two were only seen in the app's code.
- **Times.** `createdAt` on each bubble; since 3.25 also `startedAtMs` and `completedAtMs`. A command has
  `additionalData.startedAtMs`, when it really ran.
- **Prompts.** Cursor also writes prompts itself, without a `modelInfo`.
- **Subagents.** `subagentInfo{parentComposerId, subagentTypeName}`.

CLI (`store.db`) and app (`session.sqlite`): the same JSON messages, in `blobs`, and in the
`agentKv:blob:<hash>` rows that the `agentHost:prompt:<n>` rows name in order.

- **Tokens.** None.
- **Results.** `providerOptions.cursor.highLevelToolCallResult{isError, output}`, seen in the CLI; `output`
  has `success`, `failure` or `rejected`. That the app writes the same is an assumption: it shares the
  message format.
- **Times.** Only the minute in a prompt's `<timestamp>`, and `executionTime` (ms) of a command. aioptim adds
  those up from the last prompt, so when a command ran is approximate, and how long it took is not.
- **Compaction.** `providerOptions.cursor.isSummary` on the summary.
- **Subagents.** `isSubagent` in the CLI's `meta.json`, without the parent. For the app, `data.sqlite` beside
  `sessions/`: `ItemTable`, `agentHostDaemon:execConfig:<id>` → `parent.parentSessionId`.

Left out: chats of before 2026 with `conversation[]` in `composerData`, and `agent-transcripts`, which
repeat the same chats without a result.
