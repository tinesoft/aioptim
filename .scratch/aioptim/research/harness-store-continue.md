# Harness store: Continue (`cnt`)

Answers `.scratch/aigrep/issues/28-harness-store-continue.md`. Research date: 2026-12-10.

## Sources

Primary sources only. All file paths below refer to `continuedev/continue` at `main`, commit
`5522c6f44ca0ac3528b37244818fbfa39b5af470` (2026-07-20), unless a source says otherwise.

- `core/util/paths.ts`: global dir, `sessions/` folder, session file and index paths.
- `core/util/history.ts`: `HistoryManager`, the only code that reads and writes the store. It is
  shared by the VS Code extension, the JetBrains plugin (through `core/core.ts` `history/save`) and the CLI.
- `core/index.d.ts`: `Session`, `BaseSessionMetadata`, `ChatHistoryItem`, `ChatMessage`, `ToolCallState`.
- `extensions/cli/src/session.ts`, `extensions/cli/src/index.ts`, `extensions/cli/src/commands/chat.ts`,
  `extensions/cli/src/commands/ls.ts`, `extensions/cli/src/ui/hooks/useChat.ts`, `extensions/cli/src/ui/TUIChat.tsx`:
  the CLI (`cn`).
- `gui/src/redux/thunks/session.ts` and `extensions/vscode/src/ContinueGUIWebviewViewProvider.ts`:
  how the IDE fills `workspaceDirectory`. Also `extensions/vscode/package.json` (`extensionKind`).
- `core/tools/builtIn.ts`, `core/tools/definitions/*.ts`, `extensions/cli/src/tools/*.ts`: tool names and arguments.
- Docs in the repo: `docs/cli/tui-mode.mdx`, `docs/cli/headless-mode.mdx`, `docs/cli/quickstart.mdx`,
  `docs/guides/cli.mdx`.
- Project status: `README.md`, the GitHub API (`archived: false`), the releases list
  (`v2.0.0-vscode` and `v2.1.0-vscode` published 2026-06-19), and the npm registry
  (`@continuedev/cli` latest `1.5.47`, 2026-06-18).
- aikill's path note (`tinesoft/aikill` `develop`, `.scratch/aikill/research/agent-path-continue.md`).
  I re-checked every claim used here against the source above.

No local store was available to inspect: `~/.continue` does not exist on this machine. Every
format claim below comes from source code, not from observed files.

## Project status

`README.md`: *"The `continuedev/continue` repository is no longer actively maintained and is
read-only for all users"*, after a "Final 2.0.0 Release" of the VS Code extension, CLI and JetBrains
plugin. The repo is not archived on GitHub. The npm CLI's `latest` tag is `1.5.47`; no `2.x` is on
npm, so the CLI's "2.0.0" label in the README does not match npm's version number. The schema is
therefore frozen. That makes the adapter cheaper to keep correct, and existing stores will stay
around on disk.

## Store location

One global store, shared by all three surfaces (VS Code, JetBrains, CLI):

| OS | Path |
|---|---|
| macOS | `~/.continue/sessions/` |
| Linux | `~/.continue/sessions/` |
| Windows | `%USERPROFILE%\.continue\sessions\` (`os.homedir()`) |
| WSL, Windows-side store | `/mnt/c/Users/<user>/.continue/sessions/` |
| WSL, Linux-side store | `~/.continue/sessions/` inside the distro (the CLI run in WSL, or the extension forced to run in the WSL extension host) |

- **Env override:** `CONTINUE_GLOBAL_DIR` replaces `~/.continue`. A relative value is resolved
  against the cwd (`core/util/paths.ts` L27-36). The CLI's `getSessionDir()` honours the same variable
  (`extensions/cli/src/session.ts`). aigrep should honour it as well.
- **VS Code Remote-WSL:** `extensions/vscode/package.json` declares `"extensionKind": ["ui", "workspace"]`.
  VS Code prefers the first entry, so by default the extension runs on the **Windows** side. A WSL
  project's sessions then land in the Windows store, with a `vscode-remote://wsl+<distro>/...`
  `workspaceDirectory`. This is an inference from the manifest; Continue's docs say nothing about it.
- **Project-local:** none. Project-local `.continue/` folders hold config, rules and prompts only
  (aikill note; `paths.ts` has no per-project session path). An open issue (#9936, "isolate chat
  sessions by workspace directory", cited by aikill) confirms that sessions are not split by project.
- `~/.continue/dev_data/` and `~/.continue/index/` are telemetry and indexing caches, not
  transcripts. Ignore them.

## Format

Plain JSON, pretty-printed with 2-space indent. No SQLite, no JSONL.

- **`sessions/sessions.json`**: one JSON array of `BaseSessionMetadata`
  `{ sessionId, title, dateCreated, workspaceDirectory, messageCount? }`, kept in creation order
  (`history.ts` `save`).
  - `dateCreated` is **`String(Date.now())`**, i.e. epoch **milliseconds as a string**, e.g. `"1733812345678"`.
    It is not ISO 8601. aikill's note does not mention this.
  - `messageCount` is the number of `assistant` messages.
  - **Legacy marker:** `HistoryManager.list` drops entries that have a string `session_id`. Those are
    the pre-`sessionId` format (snake_case). That is the only schema-version signal. There is **no**
    explicit version field anywhere.
- **`sessions/<sessionId>.json`**: one file per session, a `Session` object with keys in this order:
  `sessionId, title, workspaceDirectory, history[], mode?, chatModelTitle?, usage?`.
  - `sessionId` is a UUID v4. The file name is authoritative: `load()` overwrites `sessionId` with
    the name.
  - `mode`: `"chat" | "agent" | "plan" | "background"`. Only the IDE GUI sets it.
  - `chatModelTitle`: the user-facing title of the selected model. Only the IDE GUI sets it.
  - `usage`: `{ totalCost, promptTokens, completionTokens, promptTokensDetails? }`. Only the CLI sets it.
- **`history[]`**: an array of `ChatHistoryItem`:
  `{ message, contextItems[], editorState?, modifiers?, promptLogs?, toolCallStates?, reasoning?,
  appliedRules?, conversationSummary? }`.
  - `message.role` is one of `user | assistant | thinking | system | tool`. `system` is stripped
    before saving (`modifySessionBeforeSave` in the CLI). `content` is a string or
    `[{type:"text",text} | {type:"imageUrl",...}]`.
  - `assistant` / `thinking` messages may carry `toolCalls[]` (OpenAI shape:
    `{id, type:"function", function:{name, arguments /* JSON string */}}`) and `usage`.
  - `tool` messages: `{role:"tool", content: string, toolCallId}`.
  - `toolCallStates[]` (on assistant items): `{toolCallId, toolCall, status, parsedArgs, output?: ContextItem[]}`,
    where `status` is one of `generating|generated|calling|errored|done|canceled`. Both the IDE and
    the CLI (`extensions/cli/src/stream/handleToolCalls.ts`) record tool results here.
  - `promptLogs[]`: `{modelTitle, modelProvider, prompt, completion}`. These can be large; skip
    them when indexing.
  - `contextItems[]`: attached `@file`/`@code` context, `{name, description, content, uri?}`.

## Field mapping to `Session` / `Message`

| aigrep field | Source | Notes |
|---|---|---|
| `id` | file stem / `sessionId` | UUID |
| `project` | `workspaceDirectory` | **Two encodings.** CLI: plain `process.cwd()` path. IDE: a **URI string** (`folder.uri.toString()` in VS Code, `toUriOrNull()` in JetBrains), e.g. `file:///home/u/proj`, `file:///c%3A/Users/u/proj`, `vscode-remote://wsl+Ubuntu/home/u/proj`. Percent-decode `file://` URIs; map `wsl+<distro>` to a WSL path. Only the first workspace folder is stored. May be `""`. |
| `project_exists` (orphan) | `stat(project)` | Treat an empty `workspaceDirectory`, or a non-`file` URI that cannot be resolved, as unknown rather than orphan. |
| `branch` | **none** | Sources are silent: no git branch is stored in sessions. Use `None`. |
| `model` | `chatModelTitle` (IDE) or `promptLogs[].modelTitle` (both surfaces, when present) | The CLI never sets `chatModelTitle`; fall back to `promptLogs`, else `None`. |
| `started` | `sessions.json` `dateCreated` (epoch ms string) | Fallback: file birthtime, which is what `cn ls --json` reports (`getSessionMetadataWithPreview`). |
| `duration` | file mtime minus `started` | Approximate. **No per-message timestamps exist** in the schema. The only times are `reasoning.startAt/endAt` on thinking items. |
| `Message.ts` | none | Interpolate, or use `started` for every message. Flag this in Sources. |
| `Message.role` | see below | |
| `files_touched` | tool-call args `filepath` / `file_path` | |
| `source_path` | the `<id>.json` path | |

Role mapping:

- `user` -> **User**. Text is `content` (string, or the concatenated text parts).
- `assistant` with text -> **Agent**. Fenced code blocks in the text -> **Code** (`lang` from the fence).
- `thinking` -> **Agent**, or skip it. It is reasoning, not output; recommend indexing it but
  hiding it by default.
- `assistant.toolCalls[]` / `toolCallStates[]` by tool name:
  - Shell: `run_terminal_command` (IDE, arg `command`), `Bash` (CLI, arg `command`) -> **Shell**.
    Output is the matching `tool` message `content` or `toolCallStates[].output[].content`.
  - Edits: `edit_existing_file` (`filepath`, `changes`), `single_find_and_replace` (`filepath`,
    `old_string`, `new_string`), `multi_edit` (`filepath`, `edits[]`), `create_new_file`
    (`filepath`, `contents`); CLI `Edit` (`file_path`, `old_string`, `new_string`), `MultiEdit`
    (`file_path`, `edits[]`), `Write` (`filepath`, `content`) -> **Diff**. Synthesize
    `-old`/`+new` lines from the arguments. No unified diff is stored.
  - Everything else (`read_file`, `grep_search`, `ls`, `fetch_url_content`, CLI `Read`, `Search`,
    `List`, `Fetch`, `Subagent`, MCP tools, ...) -> **Tool**.
- `tool` messages: attach them to the tool call they answer (`toolCallId`) as its output. Do not
  emit them as separate messages.

## Resume

**plan.md says `none`, and the mock says `why: 'reopens in the editor only'`. Both are only partly
right.** The `cn` CLI can open past sessions, but **no flag resumes a given session by id in place**:

- `cn --resume`: loads the session file with the **newest mtime in the whole store**, not one
  chosen by id or cwd (`session.ts` `loadSession`; docs: "Resume the most recent session").
- `cn --fork <sessionId>`: loads session `<sessionId>` and starts a **new** session (new UUID)
  seeded with its history (`chat.ts` `initializeChatHistory`, `useChat.ts`). This is the only
  by-id entry point. It never modifies the original file. The new session records the **current
  cwd** as `workspaceDirectory`, so run it from the project dir.
- `cn ls`: an interactive picker. `cn ls --json` prints `{sessions:[{id,timestamp,workspaceDirectory,title,firstUserMessage,...}]}`.
  On selection, `ls.ts` sets `CONTINUE_CLI_TEST_SESSION_ID` and calls `chat(..., {resume:true})`.
  But `loadSession()` still picks the newest-mtime file, so in the source as written the picker
  may not reopen the chosen session. I have not checked this at runtime. `/resume` inside the TUI
  goes through `loadSessionById` (`TUIChat.tsx`) and does work by id, but only interactively.
- IDE: sessions reopen from the history panel only. No command line exists.

Recommendation: `resume = Some("cn --fork {id}")`, run in `project`, labelled in the UI as
"fork" (continues the conversation under a new id). The alternative is to keep `None` with
`no_resume_why = "cn has no resume-by-id; use cn --fork {id}"`. Sessions created in the IDE can be
forked too, because the CLI reads the same store and schema. The CLI's ability to replay IDE-only
fields has not been verified. `cn` has to be installed (`npm i -g @continuedev/cli`).

## Read-only safety

- No database, no locks, no WAL. Continue writes with plain `fs.writeFileSync`, with **no
  temp-file-and-rename** (`history.ts` `save`). It rewrites the whole `<id>.json` and the whole
  `sessions.json` on every save. The CLI saves after every history update and token-usage update.
- A reader can therefore see a **truncated, half-written file**. On a JSON parse error, retry
  after a short delay, then skip the file with an adapter warning. Never fail the whole scan.
- Never call anything that writes. Continue's own `getSessionsFolderPath` / `getSessionsListPath`
  **create** the folder and an empty `sessions.json` when either is missing. aigrep must only
  `stat` and `read`, and must treat a missing `sessions.json` as "list `*.json` instead".
- Discovery: enumerate `sessions/*.json` except `sessions.json`. Do not rely only on the index:
  `HistoryManager.list` and `cn ls` both tolerate files that are missing from it.

## Support level

plan.md: **experimental**. The evidence supports **partial**:

- Positive: a stable, documented-in-code JSON schema that is now frozen; an explicit project
  path; tool calls with structured arguments; a by-id (fork) CLI entry point.
- Negative: no per-message timestamps, no git branch, model only sometimes present, two encodings
  of `workspaceDirectory`, non-atomic writes, an unmaintained upstream, and no real store
  inspected for this report.

Recommend **partial**. Drop to experimental if fixture testing against a real IDE-produced store
shows drift.

## Fixture plan

No real store was available. Build the fixtures from a real run, not by hand:

1. In a throwaway VM or container: `npm i -g @continuedev/cli`, set
   `CONTINUE_GLOBAL_DIR=$PWD/fixture-home`, and set a test API key in env (not in config).
   Run `cn` in a scratch git repo, and ask it to read a file, run `ls`, edit a file, and answer
   with a fenced code block. That covers user / agent / tool / shell / diff / code.
2. Run `cn --fork <id>` once, to get a second session that has the same history and a new id.
3. Copy `fixture-home/sessions/` into the adapter's `tests/fixtures/continue/`. Add one
   hand-reduced IDE-style session whose `workspaceDirectory` is a `file:///` URI, one with
   `vscode-remote://wsl+Ubuntu/...`, one legacy `session_id` index entry, one truncated
   `<id>.json`, and a `sessions.json` that is missing one entry.
4. Remove `promptLogs` (it holds the full system prompt and may hold env details), `usage.totalCost`,
   and any `contextItems` content outside the scratch repo. Grep for `sk-`, `key`, `token` and
   `$HOME` before committing.

## Differences from plan.md and the mock

- **Resume:** plan.md says `none`; the mock says `null` with "reopens in the editor only".
  Actually, the CLI `cn` exists. `cn --fork {id}` is a by-id entry point (new id), and `cn --resume`
  reopens only the most recent session. Neither is a true resume-by-id.
- **Support:** plan.md says experimental. The evidence supports **partial**.
- **Store path:** the mock's `~/.continue/sessions` is correct. Add the `CONTINUE_GLOBAL_DIR`
  override, the Windows path `%USERPROFILE%\.continue`, and the Windows-side store for Remote-WSL.
- **Mock `ag:'continue'`:** the CLI binary is `cn` (`extensions/cli/package.json` `bin`).

## Where sources are silent

- No git branch and no per-message timestamps exist in the schema.
- No docs page describes the session file format. Everything here is from code.
- Behaviour of the extension under VS Code Remote-WSL is inferred from `extensionKind`, not documented.
- Whether `cn ls` selection really reopens the chosen session (this is a reading of the code, not checked at runtime).
- Whether files written by versions before the `sessionId` rename (`session_id`) still exist in
  the wild, and what their per-session shape was. The source keeps only the index filter.

## What aioptim's rules need

Added 2026-12-24 for ticket 15, from the source at `5522c6f`. **Not checked on a real session.**

- **Tokens.** Only the command line records them: `message.usage` on each response (`promptTokens`,
  `completionTokens`, `promptTokensDetails.cachedTokens` and `.cacheWriteTokens`), and `usage`, the sum for
  the session. The sum has more than the messages: requests for a summary, subagents, and
  responses that a summary replaced. aioptim counts that rest for the session, not for a call. A
  session from an editor has no tokens, so its savings are unknown.
- **Cached tokens.** With Anthropic models, `promptTokens` leaves them out. With OpenAI models it has them
  in, and nothing records how many: they all count as fresh, so the cost is too high.
- **Model.** `promptLogs[].modelTitle` on the response, else `chatModelTitle`. Both are the title from the
  user's config, which can differ from the model's name, and then there is no price. The command
  line often records neither.
- **Times.** None on messages. `sessions.json` has `dateCreated` in milliseconds; the last change is the
  file's own time. So there are no slow commands, idle time or cache breaks to find.
- **Errors.** `toolCallStates[].status`: `errored`, or `canceled` when the user refused. The command line's
  `Bash` fails only when the command also wrote to stderr; without that, a failed command looks
  like a success. In an editor the status is `done`, and the output has
  `status: "Command failed with exit code N"`.
- **Reads.** `read_file_range` has `startLine` and `endLine`, both from 1 and included. `Read` and `read_file`
  read whole files. The path is `filepath`; the command line's `Edit` and `MultiEdit` use `file_path`.
- **Summaries.** `conversationSummary`. The command line replaces the whole history with one message that
  holds it. An editor sets it on the last message that it covers, and keeps the others.
- **Forks.** `cn --fork` copies the messages under a new id and starts the sum again at zero. No id is
  shared, so aioptim recognizes a copied response by the conversation up to it.
- **Later rules.** An edit has `old_string` and `new_string`, alone or in `edits`. An empty search starts with
  `No matches found`. How many lines a file has isn't recorded, so there is no "whole read".
- **Add-ons.** aioptim doesn't read this harness's own setup yet, so it doesn't note which it used.
