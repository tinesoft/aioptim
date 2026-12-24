# Harness store: GitHub Copilot (VS Code), `cpv`

Research for `.scratch/aigrep/issues/12-harness-store-copilot-vscode.md`. Researched 2026-12-10.

**Primary sources.** VS Code source, `microsoft/vscode` at commit
[`90721649`](https://github.com/microsoft/vscode/tree/90721649b382cbfadae434471e50efa717a7513a) (2026-12-10).
GitHub Copilot Chat now lives in that repo under `extensions/copilot/`. The old
`microsoft/vscode-copilot-chat` repo is archived, and its README says "This project has been moved into the main
VS Code repository". Official docs from `microsoft/vscode-docs` (`docs/configure/settings.md`,
`docs/remote/troubleshooting.md`). I also looked read-only at the local `~/.vscode-server` in this
devcontainer. It contains **no Copilot data**: Copilot is not installed here, so **I could not inspect a real
Copilot store on this machine**. I re-checked the prior aikill research
([agent-path-copilot.md](https://github.com/tinesoft/aikill/blob/develop/.scratch/aikill/research/agent-path-copilot.md)),
which was based on a real macOS install, against the source.

Below, `S/` is short for `https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/`.

## Key finding: sessions belong to VS Code core, not to Copilot

The chat UI, the session model and its persistence are all **VS Code workbench core**
(`src/vs/workbench/contrib/chat`). Copilot only provides the agent and model. So the transcript store is the same
for any chat in VS Code, and the format is versioned with VS Code releases, not with the Copilot extension.
Copilot Chat writes a **second, lossy** SQLite index of its own (`session-store.db`, see below).

## Store locations

### User data dir (`<UD>`)

From `getDefaultUserDataPath` ([S/src/vs/platform/environment/node/userDataPath.ts](https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/src/vs/platform/environment/node/userDataPath.ts)):
`<appData>/<productName>`. Overrides are checked in this order: `VSCODE_PORTABLE` → `<VSCODE_PORTABLE>/user-data`,
then `VSCODE_APPDATA` → `<VSCODE_APPDATA>/<productName>`, then `--user-data-dir`. If none is set, the default is:

| OS | Stable (`Code`) | Insiders (`Code - Insiders`) |
|---|---|---|
| macOS | `~/Library/Application Support/Code` | `~/Library/Application Support/Code - Insiders` |
| Linux | `${XDG_CONFIG_HOME:-~/.config}/Code` | `${XDG_CONFIG_HOME:-~/.config}/Code - Insiders` |
| Windows | `%APPDATA%\Code` (fallback `%USERPROFILE%\AppData\Roaming`) | `%APPDATA%\Code - Insiders` |
| WSL (Windows store seen from WSL) | `/mnt/c/Users/<u>/AppData/Roaming/Code` | `/mnt/c/Users/<u>/AppData/Roaming/Code - Insiders` |

The Stable paths match the official docs (`docs/configure/settings.md`: `%APPDATA%\Code\User\settings.json`,
`$HOME/Library/Application Support/Code/User`, `$HOME/.config/Code/User`). The OSS repo does not contain
Microsoft's `product.json`, so the product name **`Code - Insiders`** is not in the source. It comes from the
aikill on-machine observation. The docs pages I checked do not state the Insiders desktop path. Portable mode uses
`<VSCODE_PORTABLE>/user-data` (source). Profiles do not move chat data: the chat store uses `workspaceStorageHome`
and `defaultProfile.globalStorageHome`.

### Files under `<UD>/User/`

From [S/…/chat/common/model/chatSessionStore.ts L38–79, L784–795](https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/src/vs/workbench/contrib/chat/common/model/chatSessionStore.ts#L38-L79):

| What | Path |
|---|---|
| **Sessions of a folder/workspace window** | `workspaceStorage/<wsId>/chatSessions/<sessionId>.jsonl` (≥ 1.109), or `<sessionId>.json` (< 1.109, or when `chat.useLogSessionStorage: false`) |
| Sessions of an empty window | `globalStorage/emptyWindowChatSessions/<sessionId>.json[l]` |
| Legacy empty-window location (read fallback) | `workspaceStorage/no-workspace/chatSessions/<sessionId>.json` |
| Sessions transferred between workspaces | `globalStorage/transferredChatSessions/<sessionId>.json` |
| Workspace → folder mapping | `workspaceStorage/<wsId>/workspace.json` = `{"folder":"<uri>"}` or `{"workspace":"<.code-workspace uri>"}` ([S/src/vs/platform/storage/electron-main/storageMain.ts L424–490](https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/src/vs/platform/storage/electron-main/storageMain.ts#L424-L490)) |
| Session index (title, timing, flags) | key `chat.ChatSessionStore.index` in `workspaceStorage/<wsId>/state.vscdb`. For empty windows it is in `globalStorage/state.vscdb` (APPLICATION scope) |
| Pre-file-storage legacy sessions | key `interactive.sessions` in the same `state.vscdb` ([chatServiceImpl.ts L78](https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/src/vs/workbench/contrib/chat/common/chatService/chatServiceImpl.ts#L78)). They are migrated to files on first load |
| Edit snapshots (agent edits, undo) | `workspaceStorage/<wsId>/chatEditingSessions/<sessionId>/state.json` + `contents/<hash>` ([chatEditingSessionStorage.ts L22–62](https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/src/vs/workbench/contrib/chat/browser/chatEditing/chatEditingSessionStorage.ts#L22-L62)) |
| Copilot's own lossy index | `globalStorage/github.copilot-chat/session-store.db` (see below) |

`<wsId>` comes from [S/src/vs/platform/workspaces/node/workspaces.ts](https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/src/vs/platform/workspaces/node/workspaces.ts):

- Local folder: `md5(fsPath + salt)`. The salt is the inode on Linux, birthtime on macOS and Windows.
- Remote folder: `md5(uri.toString())`.
- `.code-workspace`: `md5(path)`, lower-cased on non-Linux.

So aigrep **cannot compute** `<wsId>`. It must enumerate `workspaceStorage/*/` and read each `workspace.json`.
VS Code keeps only 400 sessions in the index per store (`maxPersistedSessions = 400`, `trimEntries`). The
trimming removes index entries, and the source does not show the files themselves being deleted. Treat files
missing from the index as still readable.

### Remote, WSL, devcontainer, SSH, Codespaces

- **Transcripts stay on the client (UI) machine.** `ChatSessionStore` runs in the workbench and writes to
  `environmentService.workspaceStorageHome`, which is the desktop `<UD>/User/workspaceStorage`. For a remote
  window, `workspace.json` holds a `vscode-remote://…` URI, for example `vscode-remote://wsl%2BUbuntu/home/u/proj`,
  `vscode-remote://dev-container%2B<hex>/workspaces/proj` or `vscode-remote://ssh-remote%2Bhost/…`. A WSL user's
  Copilot transcripts are therefore on the **Windows** side (`/mnt/c/…/AppData/Roaming/Code/User/workspaceStorage`).
  What I saw here agrees: this devcontainer's `~/.vscode-server/data/User/workspaceStorage/<id>/` contains only
  `vscode.lock` and extension folders. There is no `state.vscdb` and no `chatSessions/`.
- **The server data dir** is `--server-data-dir`, else `$VSCODE_AGENT_FOLDER`, else `~/<serverDataFolderName>`.
  Its user data is `<that>/data` ([S/src/vs/server/node/server.main.ts L41–42](https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/src/vs/server/node/server.main.ts#L41-L42)).
  The docs give `~/.vscode-server` and `~/.vscode-server-insiders` (`docs/remote/troubleshooting.md`). Copilot Chat
  declares no `extensionKind`, so it runs as a workspace extension on the remote host. Its `session-store.db`
  for remote windows is therefore at `~/.vscode-server[-insiders]/data/User/globalStorage/github.copilot-chat/session-store.db`
  on the remote or container. In a devcontainer it disappears when the container is rebuilt.
- **Orphan check for remote sessions:** you can only check whether `vscode-remote` paths exist from inside that
  remote. If aigrep runs in WSL and reads the Windows store, it can map `wsl+<distro>` URIs for its own distro to
  local paths. For other authorities (`dev-container`, `ssh-remote`, `codespaces`), set `project_exists` to
  "unknown" rather than calling them orphans.

## Format and schema

### Session file `<sessionId>.jsonl` (VS Code ≥ 1.109, default)

This is a **mutation log**, not one message per line
([S/…/model/objectMutationLog.ts L195–215, L345–395](https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/src/vs/workbench/contrib/chat/common/model/objectMutationLog.ts#L195-L215)).
Each line is one of:

```
{"kind":0,"v":<full ISerializableChatData>}          // Initial, must be the first line
{"kind":1,"k":["requests",3,"modelState"],"v":…}     // Set the value at a path
{"kind":2,"k":["requests"],"v":[…],"i":5}            // Push: if i is set, truncate the array to i first, then append v
{"kind":3,"k":[…]}                                   // Delete the value at a path
```

To get the session, replay every line in order. The writer appends. It **rewrites the whole file** as a single
`kind:0` line when the line count goes past the compaction threshold (1024 for chat sessions:
`super(storageSchema, 1024)` in [chatSessionOperationLog.ts](https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/src/vs/workbench/contrib/chat/common/model/chatSessionOperationLog.ts#L206-L226)).
The legacy `<sessionId>.json` file is the same object, already replayed. If both files exist, the reader prefers
`.jsonl`.

### Session object (`ISerializableChatData`, `version: 3`)

Fields from `storageSchema` and `requestSchema` in `chatSessionOperationLog.ts` (L132–226) and from
[chatModel.ts L2205–2420](https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/src/vs/workbench/contrib/chat/common/model/chatModel.ts#L2205-L2420).
Versions 1, 2 and 3 can all appear on input (`ISerializableChatDataIn`). v2 has `computedTitle` and v3 has
`customTitle`.

- Session: `version`, `sessionId`, `creationDate` (epoch ms), `customTitle`, `initialLocation`,
  `responderUsername`, `requests[]`, `inputState` (draft, including `selectedModel`), `repoData`,
  `workingDirectory`, `pendingRequests`, `hasPendingEdits`, `sessionCostInfo`.
- `repoData` (`IExportableRepoData`): `workspaceType`, `remoteUrl`, `localBranch`, `remoteTrackingBranch`,
  `localHeadCommit`, `diffs[]` (`relativePath`, `changeType`, `unifiedDiff`), `diffsStatus`. This field was
  added recently, so older files do not have it.
- Request: `requestId`, `timestamp` (ms), `message` (`{text, parts}`; a plain string in old files),
  `variableData.variables[]` (attachments), `agent` (`{id, …}`, for example the Copilot edits agent),
  `modelId`, `modeInfo`, `response[]`, `responseId`, `responseTimestamp`, `elapsedMs`, `modelState`
  (Complete/Cancelled/Failed…), `result`, `editedFileEvents[]` (`{uri, eventKind: 1 keep | 2 undo | 3 user}`),
  `contentReferences`, `promptTokens`, `completionTokens`, `vote`, `isSystemInitiated`.
- `response[]` parts (`SerializedChatResponsePart`):
  - A **bare `{value: "...markdown"}`** with no `kind` is agent prose. Code blocks are fenced inside it.
  - `thinking`: reasoning text.
  - `toolInvocationSerialized` ([chatService.ts L1267–1291](https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/src/vs/workbench/contrib/chat/common/chatService/chatService.ts#L1267-L1291)):
    `toolId`, `toolCallId`, `invocationMessage`, `pastTenseMessage`, `resultDetails`, `startedAt`/`completedAt`,
    `toolSpecificData`. When `toolSpecificData.kind == "terminal"`
    ([L724–830](https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/src/vs/workbench/contrib/chat/common/chatService/chatService.ts#L724-L830)),
    it carries `commandLine.original`/`userEdited`/`toolEdited`, `cwd`, `terminalCommandOutput.text` (can be
    `truncated`) and `terminalCommandState.exitCode`/`duration`.
  - `textEditGroup` (`uri`, `edits: TextEdit[][]`): file edits.
  - `codeblockUri`, `inlineReference`, `multiDiffData`, `workspaceEdit`, `notebookEditGroup`.
  - `progressTaskSerialized`, `elicitationSerialized`, `confirmation`, `warning`, `info`, `undoStop`.

### Index entry (`state.vscdb` → `ItemTable`, key `chat.ChatSessionStore.index`)

The value is JSON: `{version:1, entries:{<id>:{sessionId, title, lastMessageDate, timing:{created,
lastRequestStarted, lastRequestEnded}, initialLocation, isEmpty, isExternal, lastResponseState, workingDirectory,
stats, hasPendingEdits}}}` (`chatSessionStore.ts` L860–925). The table is `ItemTable(key TEXT UNIQUE, value BLOB)`
([S/src/vs/base/parts/storage/node/storage.ts L343](https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/src/vs/base/parts/storage/node/storage.ts#L343)).
aigrep only needs it for titles and to drop `isEmpty` sessions. Everything else is in the session file.

### Copilot `session-store.db` (secondary, lossy)

Path: `<UD>/User/globalStorage/github.copilot-chat/session-store.db`
([extensions/copilot/src/extension/extension/vscode-node/services.ts L275–282](https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/extensions/copilot/src/extension/extension/vscode-node/services.ts#L275-L282)).
If no global storage is available, the fallback is `os.tmpdir()/copilot-session-store.db`.

Schema v3 ([extensions/copilot/src/platform/chronicle/node/sessionStore.ts L188–290](https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/extensions/copilot/src/platform/chronicle/node/sessionStore.ts#L188-L290)):
- `sessions(id, cwd, repository, host_type, branch, summary, agent_name, …, created_at, updated_at)`
- `turns(session_id, turn_index, user_message, assistant_response, timestamp)`
- `checkpoints`, `session_files(file_path, tool_name, turn_index)`, `session_refs`
- the FTS5 table `search_index`
- `schema_version`

It is filled from OTel spans, and only while `github.copilot.chat.localIndex.enabled` is on (default true, tagged
`onExp`). Assistant responses are **truncated to 5000 chars** (`MAX_ASSISTANT_RESPONSE_LENGTH`). The `cwd` column
is the first workspace folder's `fsPath`. `branch` comes from span attributes. Its `sessions.id` is the chat
session id taken from spans (`sessionStoreTracker.ts` L219–265). The source suggests this is the same UUID as
the `chatSessions` file name, but **I did not verify that on real data.** Use the database only to **enrich**
transcripts with `branch`, `cwd` and `session_files`. Do not use it as the transcript source.

## Mapping to aigrep's `Session` / `Message`

| aigrep field | Source |
|---|---|
| `id` | `sessionId`, which is also the file stem (a UUID from `generateUuid`) |
| `project` | `workspace.json` `folder` (`file://` → path), or `workspace` (a `.code-workspace` file; use its directory). Prefer the session's `workingDirectory` when it is set. Empty-window sessions have no project, so use `~` or "none" |
| `project_exists` | Check the path exists for `file://`. For `vscode-remote://`, see the Remote section |
| `branch` | `repoData.localBranch`, else `session-store.db` `sessions.branch`, else `None` |
| `model` | the last `requests[].modelId` (e.g. `copilot/…`), else `inputState.selectedModel` |
| `started` / `duration` | `creationDate` → last request `timestamp + elapsedMs` (or index `timing.lastRequestEnded`) |
| User message | `requests[].message.text`, time `requests[].timestamp` |
| Agent message | markdown parts and `thinking` of `response[]` |
| Code | fenced blocks inside the markdown parts |
| Tool message | `toolInvocationSerialized` whose `toolSpecificData.kind` is not `terminal` |
| Shell message | `toolSpecificData.kind == "terminal"`: `commandLine`, `terminalCommandOutput.text`, `exitCode` |
| Diff message | `textEditGroup` (edits, not unified text), `multiDiffData`, `repoData.diffs[].unifiedDiff` |
| `files_touched` | `textEditGroup.uri`, `editedFileEvents[].uri`, `codeblockUri.uri`, `session-store.db` `session_files` |

URIs are serialized `UriComponents` objects (`{scheme, authority, path, …}`), not plain strings.

## Resume

**There is no command that resumes a session by id. The `plan.md` entry (`none`) is correct.** The evidence:

- The `code` CLI options (in [S/src/vs/platform/environment/node/argv.ts L51–60](https://github.com/microsoft/vscode/blob/90721649b382cbfadae434471e50efa717a7513a/src/vs/platform/environment/node/argv.ts#L51-L60))
  include `code chat [prompt]` with `--mode`, `--add-file`, `--maximize`, `--reuse-window` and `--new-window`.
  It always starts a **new** session. No option takes a session id.
- The core chat URL handlers (`pluginUrlHandler`, `aiCustomizationUrlHandler`, `promptUrlHandler`,
  `chatSetupContributions`) do not open local sessions.
- Copilot's `vscode://github.copilot-chat/openAgentSession?type=copilot…&id=…` (`chatSessionsUriHandler.ts`)
  opens only **cloud coding-agent** sessions (`copilot-cloud-agent`). It cannot open local transcripts.

The closest thing aigrep can do is reopen the project: `code <project>`, or for remote
`code --folder-uri <workspace.json folder uri>`. The user then picks the session from the chat history list.
Suggested `no_resume_why`: "VS Code cannot open a chat by id. `code <project>` reopens it; pick it from chat
history".

## Read-only safety

- `chatSessions/*.jsonl|json` are plain files written through `IFileService.writeFile` (append or full
  replace). They are **not locked**. A reader can see a half-written last line, or a file truncated during a
  compaction rewrite. To handle this: skip an unparsable **last** line, and if a file fails to parse, retry
  once on the next watcher event.
- `state.vscdb`: SQLite with no WAL. `useWAL` is never enabled outside tests, so it uses the default rollback
  journal, and VS Code keeps a `state.vscdb.backup`. VS Code keeps the database open while the window runs.
  Open it with `mode=ro` (URI `file:…?mode=ro`) and `busy_timeout`. Never use `immutable=1` while VS Code is
  running.
- `session-store.db` uses **WAL** locally (`-wal`/`-shm` files) and `DELETE` journal on remote hosts. Read-only
  access to a WAL database needs the `-shm` file to be writable, or the `-wal` file to be absent. The safest
  approach is to open it with `SQLITE_OPEN_READONLY`, and if that fails, copy the db, `-wal` and `-shm` to a temp
  dir and read the copy. Never checkpoint.
- `vscode.lock` in the workspaceStorage dirs belongs to the extension host. Ignore it.

## Support level

The `plan.md` and mock **`partial`** is supported by the evidence. Every role can be parsed from the session file
(user, agent, tool, shell with output, diff, code, files). Partial is still right because:

- there is no resume;
- the format is an internal, undocumented, fast-moving mutation log, with a format switch at 1.109 and fields
  added often;
- remote and devcontainer projects cannot be checked from the client;
- branch is only present in recent sessions.

Within partial, I recommend making the adapter **full-fidelity**: replay the JSONL. Flag `version` values other
than 3, and `kind` values outside 0–3, as adapter warnings.

## Differences from `plan.md` and the mock

1. **Store glob.** The mock store `~/Library/…/Code/User/workspaceStorage` is incomplete. The globs should be:
   - `<UD>/User/workspaceStorage/*/chatSessions/*.{jsonl,json}`
   - `<UD>/User/globalStorage/{emptyWindowChatSessions,transferredChatSessions}/*.{jsonl,json}`
   - `<UD>` covers Stable **and** `Code - Insiders` (and portable), plus the Windows-side paths when running
     in WSL.
   - Optionally, `<UD or ~/.vscode-server*/data>/User/globalStorage/github.copilot-chat/session-store.db` for
     enrichment.
2. **Remote sessions** are stored on the client, under `vscode-remote://` project URIs. They are not in
   `~/.vscode-server`. The mock implies a single local store.
3. **Format.** It is a JSONL **mutation log** that must be replayed, not a list of messages. The older `.json`
   files are full snapshots. The `plan.md` hint "chatSessions JSON" is only true before 1.109.
4. **Resume.** `none` is confirmed, but the reason should name `code <project>` as the fallback.
5. **Orphans.** `workspace.json` is the only path link. `<wsId>` cannot be derived from a path.

## Fixture plan

Neither the docs nor the source provide sample files. To make one:

1. Run a throwaway profile: `code --user-data-dir /tmp/cpv-ud --extensions-dir /tmp/cpv-ext <fixture-repo>`.
   Install Copilot Chat. In a git repo with a dummy file, run three short chats:
   - (a) Ask mode, a plain Q&A with a fenced code block;
   - (b) Agent mode that edits a file (`textEditGroup`) and runs `echo hi` in the terminal (terminal tool,
     with output);
   - (c) one chat in an empty window.
2. Copy `workspaceStorage/<id>/{workspace.json,chatSessions/*.jsonl}`, the `chat.ChatSessionStore.index` value
   (exported with `sqlite3 -readonly state.vscdb "select value from ItemTable where key='chat.ChatSessionStore.index'"`),
   `globalStorage/emptyWindowChatSessions/*` and `globalStorage/github.copilot-chat/session-store.db`.
3. Scrub the files: replace usernames and paths with `/home/fixture/…`, drop the `inputState.attachments`
   contents, and check that no tokens are present (`grep -i -E 'gho_|ghu_|token'`).
4. Add hand-made edge cases:
   - a legacy v2 `.json` file;
   - a `.jsonl` with a truncated last line;
   - a `.jsonl` with `kind:2`+`i` truncation;
   - a `workspace.json` with a `vscode-remote://wsl%2BUbuntu/…` folder and one with a deleted `file://` folder
     (orphan);
   - a `.code-workspace` entry.
5. Keep the files tiny (a few KB). Set them read-only for the "no writes" test.

## Where sources are silent or unverified

- The Insiders desktop product name `Code - Insiders` comes from observation (aikill), not from the OSS source
  or the docs pages I checked.
- That `session-store.db` `sessions.id` is the same as the `chatSessions` file stem is inferred from the code,
  not seen in real data.
- It is not documented whether trimmed (over-400) sessions have their files deleted. The source only removes
  index entries.
- No official documentation describes the chat session file format, its stability, or `chat.useLogSessionStorage`.
  Everything above comes from source code.
- No real Copilot store was available on this machine to check against.

## What aioptim's rules need

Added 2026-12-24 for ticket 18, from the VS Code source at the commit above. **Not checked on a real session.**
codeburn's [`copilot.ts`](https://github.com/getagentseal/codeburn/blob/main/src/providers/copilot.ts) and its notes
agree on the token fields and on the shape of the results.

- **What the model saw** is in `requests[].result.metadata`, which Copilot adds (`IResultMetadata` in
  `extensions/copilot/src/extension/prompt/common/conversation.ts`): `toolCallRounds[]` has one round per call of the
  model, with `id`, `timestamp` and `toolCalls[]{id, name, arguments}` (JSON in a string), and
  `toolCallResults{<id>: {content[].value}}` the results: text, or a tree with `text` in its leaves. A request that was
  stopped has none.
- **Tokens.** `completionTokens` sums the calls of a request; `promptTokens` is the last call's alone
  (`_setUsage` in `chatModel.ts`), cached tokens included. `modelTotals[]{model, inputTokens, cachedTokens, outputTokens}`
  sums all, but "only agent host sessions supply this today" (`chatService.ts`). Cache writes aren't recorded.
- **Model.** `modelId` is `copilot/<model>`, with dots where Anthropic writes dashes. For `copilot/auto`,
  `metadata.resolvedModel` names the one that answered.
- **Tool ids.** A round's id is the shown part's `toolCallId` plus `__vscode…`.
- **Times.** `startedAt` and `completedAt` on the part, with the wait for the user in between. A command has
  `terminalCommandState{timestamp, duration, exitCode}`: when it ran. The exit code is -1 when it was stopped.
- **Refusals.** `isConfirmed.type`: 0 denied, 5 skipped, 4 allowed by the user.
- **Errors.** `resultError`, `resultDetails.isError`, a result that starts with `ERROR while calling tool:`, or the
  exit code. `result.errorDetails.isQuotaExceeded` and `isRateLimited` for a limit.
- **Read ranges.** `startLine` and `endLine`, or `offset` and `limit`. A part of a file starts with
  ``File: `a.rs`. Lines 1 to 200 (900 lines total):``.
- **Compaction.** `metadata.summaries[].toolCallRoundId`: a summary replaced everything up to that round. A round with
  `compaction` had it done by the provider.
- **Prompts** VS Code sends itself have `isSystemInitiated` or `requestSource`; a clicked button has `confirmation`.
- **Subagents.** Only the shown parts: the `runSubagent` one has `toolSpecificData{kind: "subagent", agentName, result}`,
  and what it ran has its id in `subAgentInvocationId`.
