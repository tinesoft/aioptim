# Research: Claude Code (`cla`) store

Answers `.scratch/aigrep/issues/07-harness-store-claude-code.md`. Researched 2026-12-10 against the
official docs at code.claude.com and a real local store written by Claude Code **2.1.341** (Linux
devcontainer, read-only inspection). "Observed" marks facts seen only on disk; docs do not state them.

## Sources

- [S1] Manage sessions: https://code.claude.com/docs/en/sessions ("Where transcripts are stored",
  "Resume by session ID or name", "Name the project directory yourself")
- [S2] CLI reference: https://code.claude.com/docs/en/cli-reference (`--resume`, `--continue`,
  `--fork-session`, `--no-session-persistence`)
- [S3] Explore the .claude directory: https://code.claude.com/docs/en/claude-directory ("Directory
  locations", "Application data", "Cleaned up automatically", "Plaintext storage", "Clear local data")
- [S4] Settings: https://code.claude.com/docs/en/settings (Windows `~/.claude` = `%USERPROFILE%\.claude`,
  `CLAUDE_CONFIG_DIR`)
- [S5] Advanced setup: https://code.claude.com/docs/en/setup ("Set up on Windows", "Remove
  configuration files")
- [S6] aikill path research (secondary, re-verified here):
  https://github.com/tinesoft/aikill/blob/develop/.scratch/aikill/research/agent-path-claude.md
- [L] Local store `$CLAUDE_CONFIG_DIR=/home/node/.claude`: 11 transcripts, 3 projects, ~1,800 lines at time of survey,
  0 unparseable lines.

Claude Code is closed-source, so no source code was consulted. Where this note says "sources are
silent", neither the docs nor the changelog pages fetched cover the point.

## 1. Store location

The store root is `<config>/projects/`. `<config>` is resolved as follows:

| OS | `<config>` | Source |
|---|---|---|
| macOS | `~/.claude` | S3 "Directory locations" |
| Linux | `~/.claude` | S3 |
| Windows (native) | `%USERPROFILE%\.claude` | S3, S4 |
| WSL | `~/.claude` inside the distro (Claude Code is installed and run inside WSL, S5) | S5 |
| Any OS, override | `$CLAUDE_CONFIG_DIR` (absolute path) | S1 table, S3, S4 |

- **No XDG or `~/Library` location.** The docs give only `~/.claude` (S3). [L] confirms there is no
  `~/.config/claude`.
- **`CLAUDE_CONFIG_DIR` moves everything**, `.claude.json` included (S3: "personal settings,
  session history, plugins, and `.claude.json` file"). [L] confirms this: with the variable set,
  `.claude.json` sits at `$CLAUDE_CONFIG_DIR/.claude.json`, not in `~`. The aikill note flagged the
  variable's scope as ambiguous. Current docs resolve it: the variable is cross-platform.
- **`CLAUDE_CODE_PROJECT_DIR_NAME`** (v2.1.234+) replaces the derived `<project>` folder name with a
  fixed one. It is honoured only together with `CLAUDE_CONFIG_DIR` (S1). Because of it, a folder name
  under `projects/` may not encode a path at all.
- **WSL seeing a Windows-side store.** A native-Windows install writes to
  `/mnt/c/Users/<user>/.claude/projects/`, and a WSL install writes to the distro's `~/.claude`. The two
  installs are separate (S5). The docs do not say that either install reads the other's store
  (**sources silent**). aigrep should scan both roots: from WSL, `/mnt/c/Users/*/.claude/projects`; from
  Windows, `\\wsl$\<distro>\home\*\.claude\projects`.
- **No project-local store.** A repo's `.claude/` holds config only, never transcripts (S3 file
  reference; S6).
- **Other surfaces share the store.** The VS Code extension, the JetBrains plugin and the Desktop app
  also write to `~/.claude/` (S5 "Remove configuration files"). S3 lists Claude Desktop and Cowork
  transcripts in the same sweep table. One adapter therefore covers all of these surfaces locally.
  Cloud sessions (claude.ai/code) are not on disk.

**Store globs for `AdapterInfo.store_globs`:**

```
$CLAUDE_CONFIG_DIR/projects/*/*.jsonl            (else ~/.claude/projects/*/*.jsonl)
$CLAUDE_CONFIG_DIR/projects/*/*/subagents/*.jsonl   (subagent transcripts, see §2)
```

Exclude `*.orphaned-*.jsonl` and `*.jsonl.superseded-*`. These are set-aside copies that Claude Code
does not show in its own picker (S3).

## 2. Format and schema

- **Format.** One JSONL file per session at `projects/<project>/<session-id>.jsonl`. `<project>` is
  the working directory with every non-alphanumeric character replaced by `-`. If the result is longer
  than 200 characters, it is truncated to 200 and a hash is appended (S1). Example: `/workspaces/aigrep`
  becomes `-workspaces-aigrep` [L]. The encoding is lossy, so never decode the folder name to recover
  the Project; use each line's `cwd` instead (see §3).
- **Session id.** A UUID. The file stem equals the `sessionId` on every line [L].
- **Stability.** "The entry format is internal to Claude Code and changes between versions, so scripts
  that parse these files directly can break on any release" (S1). No published schema exists. **The
  sources are silent on any schema version marker.** The closest thing is the per-line `version` field
  (the CLI version, e.g. `"2.1.341"`) [L]. A few metadata records carry `"v":1` (`derived-from`,
  `data-flow-records`) [L].
- **Writes.** The file is append-only. Each line is one of four kinds (S1): "a message, a tool use or
  result, a record of a request Claude Code sent the model, or a metadata entry".
- **Sidecar data in `projects/<project>/<session-id>/`** (S3):
  - `subagents/agent-<id>.jsonl`: subagent transcripts in the same format. Every line has
    `isSidechain: true` and its own `agentId`. Next to each sits an `agent-<id>.meta.json` holding
    `agentType`, `description`, `worktreePath` and `model` [L].
  - `tool-results/*.txt`: large tool outputs moved out of the transcript. In that case
    `toolUseResult.persistedOutputPath` points to the file [L].
  - `memory/` (per project, not per session) holds auto-memory and is not a transcript.

### Record types observed in [L] (top-level `type`)

| `type` | Count | Meaning, and what aigrep does with it |
|---|---|---|
| `user` | 170 | Human prompt, tool result, or injected meta text. **Parse.** |
| `assistant` | 258 | One content block per line: `text`, `thinking` or `tool_use`. Several lines share one `message.id`. **Parse.** |
| `system` | 50 | `subtype`: `turn_duration` (`durationMs`), `away_summary`, `informational`, `local_command`. Use `turn_duration` for the duration; skip the rest. |
| `attachment` | 309 | Context injected into the model (env, skills, hooks, date…). Skip. |
| `api-request`, `api-request-blob`, `api-request-shape`, `api-request-route` | 332 | **Copies of what was sent to the model.** `api-request-blob.message` duplicates user and assistant content. **Must skip, or every Hit appears twice.** |
| `ai-title` | 63 | `aiTitle`: generated session title. Useful as a display name. Take the last one. |
| `last-prompt` | 70 | `lastPrompt`, `leafUuid`. Skip. |
| `file-history-snapshot`, `file-history-delta` | 40 | Checkpoint bookkeeping. Skip. |
| `cost-state` | 4 | `totalDuration`, `totalLinesAdded`/`Removed`, `modelUsage`. Optional. |
| `derived-from` | 2 | `sessions:[{id, via:"clear"}]`: lineage after `/clear`. Optional. |
| `mode`, `permission-mode`, `session-owner`, `atis-latch`, `data-flow-records`, `tools-used`, `queue-operation` | — | Metadata. Skip. `session-owner` holds account and org UUIDs. |

The **first line of a file is usually metadata** (`mode`, `session-owner`, …) without a `cwd` [L].
The adapter must scan forward to the first `user`/`assistant` line to get the project.

## 3. Fields aigrep needs

These fields appear on every `user`, `assistant`, `system` and `attachment` line [L]:
`uuid`, `parentUuid`, `sessionId`, `timestamp` (ISO-8601 UTC), `cwd`, `gitBranch`, `version`,
`isSidechain`, `entrypoint` (`cli` observed), `userType`.

| `Session` field | Where it comes from |
|---|---|
| `id` | `sessionId`, which equals the file stem |
| `project` | `cwd` of the first `user` line. `cwd` can change mid-session: [L] has one session with 2 distinct values, after `cd`/`/cd`. **Use the first value** (S1: `/cd` relocates the session to the new project folder anyway). |
| `project_exists` (Orphan) | `stat(project)`. The docs give no orphan marker. `<config>/.claude.json` `projects` keys list the known projects [L, S3] but are not needed. |
| `branch` | `gitBranch`. It changes per line (one session in [L] spans 3 branches). Use the first non-`HEAD` value, or the most frequent. `HEAD` appears for a detached HEAD [L]. |
| `model` | `assistant.message.model`, e.g. `claude-opus-5-5`. `requestedModel` and `advisorModel` also exist [L]. Use the most frequent, or the last. |
| `started` | `timestamp` of the first record that carries one |
| `duration` | Last timestamp minus first. Alternatively, the sum of `system/turn_duration.durationMs` (active time). |
| `source_path` | The `.jsonl` path |

### Message → Role mapping

| Store shape [L] | Role | Text / extras |
|---|---|---|
| `user` with `message.content` a string, not `isMeta`, not starting with `<command-`, `<local-command-`, `<bash-` | **user** | Content |
| `user` with string content `<bash-input>CMD</bash-input>` (the `!` prefix), followed by a `user` line `<bash-stdout>…</bash-stdout><bash-stderr>…</bash-stderr>` | **shell** | `CMD`. Output goes to `shell_output`. |
| `user` with string content `<command-name>/x</command-name>…` (slash command) | **user** (text `/x args`) | `<local-command-stdout>` lines are their output; drop them or fold them in |
| `user` with `isMeta: true` (expanded skill/command text) | skip | — |
| `assistant` block `text` | **agent** | Fenced blocks go to `code` (the first fence as `(lang, lines)`), or become separate **code** Messages |
| `assistant` block `thinking` | skip (often empty or signed only [L]) | — |
| `assistant` block `tool_use` with `name: "Bash"` (also `PowerShell` on Windows, inferred from S5) | **shell** | `input.command`. Output comes from the matching `user` `tool_result` line's `toolUseResult.stdout`/`stderr`, matched on `tool_use_id`. |
| `assistant` `tool_use` with `name` in `Edit`, `Write`, `MultiEdit`, `NotebookEdit` | **diff** | `toolUseResult.structuredPatch[]` (`oldStart, oldLines, newStart, newLines, lines[]` with `+`/`-`/space prefixes) goes to `diff_lines`. `Write` has `type: "create"` and the full `content`. `files_touched` comes from `input.file_path`. |
| any other `tool_use` (`Read`, `Grep`, `Glob`, `Agent`, `WebFetch`, `mcp__*`, …) | **tool** | `name` plus a short summary of `input`. `Read`/`Grep`/`Glob` paths go to `files_touched`. |
| `user` block `tool_result` | not its own Message | Attach it to its `tool_use` Message, matched on `tool_use_id`. `toolUseResult` is a dict for most tools but **can be a plain string** (e.g. errors) [L]. |

`MultiEdit` and `NotebookEdit` were not seen in [L]. Their `toolUseResult` shape is unverified
(**sources silent**). Parse them defensively.

**Ordering.** Use file order. `parentUuid` forms a tree: `/rewind` and edited prompts create
branches. **The sources are silent on how to tell the active branch from an abandoned one.** For
search, index every line once. Do not try to reconstruct the active path.

**Compaction.** S1 and S2 mention compacted sessions ("the last compaction's summary"). No compacted
session exists in [L], so the record shape is unverified (**sources silent**). Tolerate unknown
`system` subtypes and `user` lines that carry summary flags.

## 4. Resume

- **Command: `claude --resume <session-id>`** (alias `-r`). This confirms plan.md's `claude --resume {id}`
  (S1, S2). `--resume` also accepts a name, a title, or the absolute path to the `.jsonl` file (S1).
- **Working directory.** Since v2.1.223 the ID lookup searches the current project and its worktrees,
  then every other project on the machine, so the command works from any folder (S2). Run it from the
  session's project folder anyway. A session resumed in another folder runs there, and tools act on that
  folder. Claude Code's own picker copies a `cd` plus resume command for this reason (S1). Recommended
  template: `cd {project} && claude --resume {id}`.
- **Orphan.** When the project folder is gone, Claude Code "resumes the session in your current
  directory" (S1). aigrep can still offer resume.
- **Ambiguity.** If the same ID exists in more than one *other* project, the lookup fails with
  `No conversation found with session ID: <id>` (S1). Passing the `.jsonl` path avoids this:
  `claude --resume {source_path}`.
- **Exceptions.**
  - `-p` and Agent SDK sessions do not appear in the picker but resume by ID (S1).
  - Subagent transcripts (`subagents/*.jsonl`) are not standalone sessions. Resume the parent session
    id instead. This is inferred from S3 ("removed with the parent session"). The docs do not say
    whether `--resume` accepts a subagent file (**silent**).
  - A session still running in the background is attached to rather than re-loaded (S1).
- **Fork.** Add `--fork-session` to resume a copy of the session under a new ID (S2).

## 5. Read-only safety

- **No database and no locks.** The store is plain JSONL, appended as the session runs (S1 "saved
  continuously"). [L]: running `claude` processes held **no** `.jsonl` file descriptor open, so they
  appear to open, append and close. The sources are silent on any locking (**silent**).
- **Risks.**
  - (a) The last line may be partially written while a session is live. Ignore a trailing line that
    does not parse, and re-read it when the file's (mtime, size) changes.
  - (b) Claude Code may rename a transcript to `.orphaned-…` or `.superseded-…` (S3). The watcher must
    handle renames.
  - (c) The retention sweep deletes transcripts older than `cleanupPeriodDays` (default 30) at startup
    (S3). aigrep's Index will then hold sessions whose source file is gone. Keep them, marked as
    source-missing.
- **How to read.** Open the file read-only (`File::open`) and never create files under `<config>`.
  `sessions/*.json` (one per live process: `pid`, `sessionId`, `cwd`, `status`) [L, S3] can tell
  aigrep a session is live. aigrep may read it; it must never write it.
- **Privacy.** Transcripts are plaintext and contain tool output, file contents, the system prompt and
  request parameters (S3 "Plaintext storage"). Redaction must apply to all of it.

## 6. Support level

**Recommend `full` (●), as plan.md has it.** The store holds complete text for every Role, structured
diffs (`structuredPatch`), shell commands and output, cwd, branch, model and timestamps on every
line, and a documented resume command. The one caveat is the officially unstable schema (S1).
Handle it with the per-line `version` field: show an adapter warning in Sources when it is newer than
the newest version tested, and skip unknown `type` values without failing.

## 7. Differences from plan.md and the mock

- **Resume command matches** (`claude --resume {id}`). Prefer `cd {project} && claude --resume {id}`.
  Fall back to passing the `.jsonl` path when the ID is ambiguous.
- **Store path in the mock (`~/.claude/projects`) is correct**, but incomplete. It needs:
  - `$CLAUDE_CONFIG_DIR` first;
  - `%USERPROFILE%\.claude` on Windows;
  - `/mnt/c/Users/*/.claude` from WSL;
  - the `subagents/` sub-transcripts;
  - excluding `.orphaned` and `.superseded` files.
- **The data model has gaps.**
  - The project must come from `cwd`, never from the folder name.
  - Branch and model vary within one session, but `Session.branch` and `Session.model` hold one value.
    Pick the first or the most frequent.
  - There is no `title` field, although `ai-title` gives a good one. Consider `title: Option<String>`.
  - Subagent transcripts need a decision: index them as child Messages of the parent Session (with
    `isSidechain`), or as separate Sessions. Their `cwd` is a worktree path that is often deleted
    later, which would show up as a false Orphan.
- **Duplicate-content trap (not in plan.md).** The `api-request-blob` records repeat the conversation.
  An adapter that indexes every `message.content` will double its Hits.

## 8. Fixture plan

The fixture must be synthetic. Real transcripts hold the system prompt, account and org UUIDs
(`session-owner`), credentials in tool output, and very long lines.

1. **Generate.** In a temporary folder with `CLAUDE_CONFIG_DIR=$(mktemp -d)`, run three short
   sessions:
   - one interactive with `!echo hi`, a `/help` slash command, an `Edit`, a `Write` and a fenced code
     reply;
   - one `claude -p` that runs a `Bash` command and spawns one subagent;
   - one whose `cwd` is a folder you delete afterwards (an Orphan).
2. **Reduce.** Keep only these record types: `user`, `assistant`, `system/turn_duration`, `ai-title`,
   plus one each of `api-request-blob`, `attachment` and `session-owner`. The extra records test the
   skip rules. Replace UUIDs, account and org ids, and the home path with fixed placeholders. Truncate
   long strings.
3. **Hand-add edge cases.**
   - a trailing half-written line;
   - a line with an unknown `type`;
   - a line with a future `version` (to trigger the adapter warning);
   - a `toolUseResult` that is a plain string;
   - a project folder name over 200 characters (truncated name plus hash).
4. **Layout.**

   ```
   fixtures/cla/projects/-tmp-demo/<uuid>.jsonl
   fixtures/cla/projects/-tmp-demo/<uuid>/subagents/agent-x.jsonl
   fixtures/cla/projects/-tmp-demo/<uuid>/subagents/agent-x.meta.json
   fixtures/cla/projects/-tmp-gone/<uuid>.jsonl
   ```

   Keep the total under 50 KB.
5. Record the generating `claude --version` in a `fixtures/cla/README` line, so schema drift can be
   traced.

## What aioptim needs (checked on 2026-12-24, versions 2.1.341 to 2.1.356)

| Need | Where it is |
|---|---|
| When a tool really started | `call-started` (`toolUseId`, `timestamp`), usually written before the `tool_use` line. Only in some sessions. |
| Whether a shell command ran | A failed `Bash` result starts with `Exit code N`. Any other error means it was refused, blocked or malformed. |
| Files a shell command changed | `toolUseResult.bashEditDiff`: `changedFiles`, `createdFiles`, `deletedFiles`, absolute paths. |
| A usage limit | An `assistant` line with model `<synthetic>` and `error: "rate_limit"`. |
| Claude Code's own totals | `cost-state`: `totalCostUSD` and `modelUsage`. It includes some Haiku requests the transcript doesn't hold, and a fork can carry over its source's totals. |
| Tokens of a response | Every line of a response repeats the same final `usage`. |
