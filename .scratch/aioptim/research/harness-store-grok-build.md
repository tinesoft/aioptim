# Research: Grok Build (`grk`) harness store

Ticket: `.scratch/aigrep/issues/13-harness-store-grok-build.md`. Researched 2026-12-10.

## TL;DR

- **What it is.** Grok Build is SpaceXAI's (formerly xAI's) terminal coding agent. The command is
  `grok` and the built artifact is `xai-grok-pager`. It is public: macOS, Linux (glibc), Windows
  (PowerShell or Git Bash) and WSL (the Linux binary). You sign in with an account or use
  `XAI_API_KEY`. The source is Apache-2.0 at `github.com/xai-org/grok-build` [S1][S3][S5].
- **Naming caveat.** Since **2026-11-30**, "Grok Build" is also the name of the former **Cursor**
  desktop app ("Agents Window"). The `grok` TUI is now "Grok Build 2.0", running "Cursor's agent
  harness underneath" [S7][S8][S9]. In this note, `grk` means the **`grok` terminal tool only**. See
  *Differences from plan.md* for what this means for `cur` and for the legacy Cursor `agent` CLI.
- **Store.** `$GROK_HOME/sessions/<url-encoded-cwd>/<session-id>/`, where `GROK_HOME` defaults to
  `~/.grok`. There is one directory per **Session**. `summary.json` holds the metadata and
  `updates.jsonl` is the authoritative JSONL transcript of ACP `session/update` events [S2][S4].
- **Resume.** `grok --resume {id}` (short form `-r`). Run it from the **Project** folder. A UUID
  found under a different folder still resolves [S2][S4][S6].
- **Support.** `full` is justified for the documented on-disk layout. One caveat: the only public
  source snapshot is **v1.0.45 (2026-09-29)**, and 2.x (current is 2.0.13, 2026-12-05) is
  closed-source. Official docs say 2.0 keeps "sessions" across the switch, but they do not
  re-document the on-disk layout. Verify against a real 2.x install before release (see *Fixture
  plan*).

## Sources

Primary:

- [S1] `xai-org/grok-build` README (commit `2bdd1d6`, `SOURCE_REV 559751f`, crate version
  `1.0.45`, 2026-09-29): https://github.com/xai-org/grok-build
- [S2] User guide shipped in the repo:
  `crates/codegen/xai-grok-pager/docs/user-guide/17-sessions.md` (storage layout, resume,
  `summary.json` fields).
- [S3] `crates/codegen/xai-dirs/src/lib.rs`. Grok home is `$GROK_HOME` when it is non-empty,
  otherwise `<home>/.grok`. Home is `HOME` on Unix and `USERPROFILE` on Windows
  (`std::env::home_dir`).
- [S4] Source code:
  - `crates/codegen/xai-grok-config/src/paths.rs` (`encode_cwd_dirname`,
    `decode_cwd_from_dirname`, the `.cwd` file, 0700 directories).
  - `crates/codegen/xai-grok-shell/src/session/persistence.rs` (the `Summary` struct).
  - `.../session/storage/mod.rs` (file names, `SessionUpdateEnvelope`, `write_bytes_atomic`).
  - `.../session/acp_conversion.rs` (how tool output maps to ACP content).
  - `.../session/acp_session_impl/tool_dispatch.rs` (shell tool calls).
  - `crates/codegen/xai-grok-tools/src/types/output.rs` (`BashOutput`).
  - `crates/codegen/xai-grok-file-lock/src/lib.rs` (advisory flock).
  - `crates/codegen/xai-grok-session-search/src/lib.rs` (`sessions/session_search.sqlite`).
  - `crates/codegen/xai-grok-pager/src/app/cli.rs` and `.../app/session_startup.rs` (resume
    flags and resolution).
- [S5] Online docs (current, 2.x): https://docs.grok.com/build/overview,
  https://docs.grok.com/build/features/sessions.md, https://docs.grok.com/build/cli/reference.md,
  https://docs.grok.com/build/settings/reference.md (`GROK_HOME`: "Home for config, auth,
  sessions, skills, plugins, and logs"). `docs.x.ai/build/*` 301-redirects to `docs.grok.com`.
- [S6] Changelog: https://grok.com/product/build/changelog. 2.0.5 (Nov 30) is the unification and
  says sessions are kept. 2.0.6 adds `--resume=-1` and 2.0.9 adds `--resume=-N`.
- [S7] https://grok.com/news/cursor-is-now-grok-build ("Cursor becomes the Grok Build desktop
  app… The Grok Build TUI becomes its companion terminal product").
- [S8] https://docs.grok.com/build/whats-new.md ("The new Grok Build CLI combines … the Grok CLI and
  the `agent` CLI"; `grok update --channel unified` / `cursor-agent update --channel grok`).
- [S10] ACP schema, the `agent-client-protocol` crate 0.10.4 / `-schema` 0.11.4 pinned in
  `Cargo.lock`: https://agentclientprotocol.com

Secondary (context only):

- [S9] Wikipedia, "Cursor (company)" (acquisition closed 2026-08-14, rename 2026-11-30) and
  "Grok Build" (open-sourced 2026-07-16).

No local store was present on this machine (`~/.grok` is absent and there is no `/mnt/c`), so
nothing was inspected live.

## Store location

| OS | Path | Source |
|---|---|---|
| macOS / Linux | `~/.grok/sessions/` (`$GROK_HOME/sessions/` when `GROK_HOME` is non-empty) | [S2][S3][S5] |
| Windows | `%USERPROFILE%\.grok\sessions\` (`%GROK_HOME%\sessions\`). Grok uses `USERPROFILE`, not `dirs`/Known Folders | [S3] |
| WSL (Linux side) | `~/.grok/sessions/` inside the distro, because "WSL users get the Linux binary" | [S2 01-getting-started] |
| WSL seeing the Windows store | `/mnt/c/Users/<user>/.grok/sessions/` (derived from the Windows row; not documented) | inferred |

- The `GROK_HOME` value is used verbatim. The `<home>/.grok` default is canonicalized with `dunce`
  [S3].
- **No project-local session store.** A project `.grok/` holds only config, rules, workflows and
  hooks. Per the docs, project `config.toml` contributes only MCP, plugins and permissions [S5].
- **Other files in `sessions/` that are not sessions:** `session_search.sqlite` with `-wal`/`-shm`,
  which is the FTS5 cache for `grok sessions search` [S4]. Skip it and treat only directories as
  CWD groups.
- Other `~/.grok` content, such as `worktrees/`, `auth.json` (secret) and `config.toml`, is out of
  scope. **Never read `auth.json`.**

### Layout and the project path

```
$GROK_HOME/sessions/<encoded-cwd>/            # 0700
    .cwd                                       # only when <encoded-cwd> is the hashed form
    <session-id>/                              # UUIDv7 normally; -s lets a client choose a UUID
        summary.json        # metadata (pretty JSON, atomic tmp+rename writes)
        summary.json.lock   # advisory flock target; never touch
        updates.jsonl       # ACP session/update stream: the transcript (append-only)
        chat_history.jsonl  # raw model messages (chat_format_version 0|1); not needed
        system_prompt.txt, prompt_context.json, tool_definitions.json, plan.json,
        plan_mode.json, signals.json, usage.json, rewind_points.jsonl, feedback.jsonl,
        announcement_state.json, goal/state.json, compaction_checkpoints/, subagents/
```

- **`<encoded-cwd>`** is `urlencoding::encode(cwd)`, for example `%2FUsers%2Fme%2Fcode%2Fapp`. When
  that is longer than 255 bytes, Grok uses `{slug}-{blake3_hex16}` and writes the real path to
  `.cwd` (`encode_cwd_dirname` / `decode_cwd_from_dirname`) [S4]. Prefer `summary.json`
  `info.cwd`. Fall back to URL-decoding the directory name, then to `.cwd`.
- **Project to report:** `source_workspace_dir` (set for `session_kind == "worktree"` sessions,
  which run inside `~/.grok/worktrees/...`), otherwise `prompt_display_cwd` (forks), otherwise
  `info.cwd` [S4].
- **Orphan** means that path does not exist.

## Format and schema

### `summary.json` (one JSON object)

These are the fields of the `Summary` struct [S4 persistence.rs], mapped to aigrep fields:

| aigrep field | summary.json key | Notes |
|---|---|---|
| `id` | `info.id` | Same as the directory name |
| `project` | `source_workspace_dir` / `prompt_display_cwd` / `info.cwd` | See *Layout and the project path* |
| `branch` | `head_branch` (opt.) | Git branch captured when the session was **created**. Also `head_commit`, `git_root_dir`, `git_remotes` |
| `model` | `current_model_id` | The model at the latest save, e.g. `grok-build`, `grok-4.6`; 2.x allows third-party models |
| `started` | `created_at` | RFC 3339 UTC (chrono `DateTime<Utc>`) |
| `duration` | `last_active_at` (opt.) or `updated_at`, minus `created_at` | `last_active_at` only advances on content, so prefer it |
| title (display) | `generated_title`, then `session_summary` | `title_is_manual` marks a `/rename` |
| — | `parent_session_id`, `forked_at`, `session_kind` (`fork`/`subagent`/`subagent_fork`/`worktree`), `hidden` | See *Subagents and hidden sessions* |
| schema marker | `chat_format_version` (0 legacy, 1 current) | Applies to `chat_history.jsonl` only. **No version marker for `updates.jsonl`** |

Missing optional keys use `serde(default)`. Parse leniently and ignore unknown keys.

### `updates.jsonl` (one envelope per line)

The envelope is defined in [S4 storage/mod.rs, `SessionUpdateEnvelope`]:

```json
{"timestamp": 1765400000, "method": "session/update",
 "params": {"sessionId": "…", "update": {"sessionUpdate": "<kind>", …}, "_meta": {"agentTimestampMs": …}}}
```

- `timestamp` is in Unix **seconds**. `params._meta.agentTimestampMs`, when present, is more
  precise.
- `method` is either `session/update` (standard ACP [S10]) or `_x.ai/session/update` (xAI
  extensions such as `goal_updated`, `workflow_updated` and `task_backgrounded`). Ignore the
  extension lines.
- The file is append-only. Text arrives as **chunks**, so consecutive chunks of the same kind must
  be concatenated into one **Message**.

Mapping to **Role** (ACP field names are camelCase [S10]):

| `update.sessionUpdate` | Role | Extract |
|---|---|---|
| `user_message_chunk` | user | `content.text` (`content.type == "text"`; skip images) |
| `agent_message_chunk` | agent | `content.text`. Split fenced ```` ```lang ```` blocks out as **code** messages (or `Message.code`) |
| `agent_thought_chunk` | — (skip, or agent if reasoning is wanted) | reasoning text |
| `tool_call` with `kind == "execute"` | shell | Command in `rawInput.command`. Title is ``Execute `cmd` `` [S4 tool_dispatch.rs] |
| `tool_call_update` for that `toolCallId` | shell output | `content[].content.text` (the full output text), or `rawOutput.output_for_prompt`. `rawOutput.exit_code`, `rawOutput.command` and `rawOutput.current_dir` are also present (`BashOutput` [S4]) |
| `tool_call` / `tool_call_update` with `content[]` item `{"type":"diff","path","oldText","newText"}` | diff | Compute a unified diff for `diff_lines`. `path` is absolute [S4 acp_conversion.rs] |
| other `tool_call` (`read`, `search`, `fetch`, `edit`, `other`, …) | tool | `title`, `kind`, `rawInput` |
| `plan` | — (skip, or tool) | TODO list |

For **files touched**, take each `diff.path`, each `tool_call.locations[].path`, and `rawInput`
`path`/`file_path` when present.

Do not use `chat_history.jsonl`. It is model-API shaped, it changes with compaction, and it has its
own format versions. The docs name `updates.jsonl` as "the authoritative conversation log that
drives `/resume`" [S2].

### Subagents and hidden sessions

Child sessions "live in the normal sessions tree" with `session_kind: "subagent"` [S2][S4]. Mark
them as children: either exclude them from the top-level list, or show them with
`parent_session_id`. This matches how `/resume` hides them by default (`visibility.rs`).

## Resume

- **Command:** `grok --resume {id}` (`-r {id}`). Run it with the Project as the working directory.
  This is confirmed by the CLI flag definition [S4 cli.rs], the user guide [S2], the online CLI
  reference [S5] and the changelog [S6].
- **Resolution order** [S4 session_startup.rs `resolve_existing_session`]:
  1. The ID under the current folder.
  2. Any folder. It prints "Session … found locally (originally in …)" and uses that original
     folder.
  3. A title match, but only for values that are not UUID-shaped.

  So `{id}` should always be the UUID, never the title.
- **Other variants:**
  - `grok -c` / `--continue` continues the latest session in this folder.
  - `--fork-session` branches instead of continuing.
  - `-w` resumes in a fresh worktree.
  - `--resume=-N` was added in 2.0.9.
- **Worktree sessions:** run from `source_workspace_dir`. Resolution checks repo-wide candidate
  folders (`resolve_local_session_for_repo`).

## Read-only safety

- The data is plain files with no database. The one SQLite file, `sessions/session_search.sqlite`,
  is Grok's own cache. **Do not open it.**
- **Locks:** `xai-grok-file-lock` uses advisory `flock` on a separate `summary.json.lock` file.
  Machine-local slot files live under `/tmp/grok-file-lock-<euid>` [S4]. Readers must not create
  or lock these. Reading `summary.json` without the lock is safe, because writes are atomic
  (temp sibling, then rename; `write_bytes_atomic`).
- **Live sessions:** `updates.jsonl` is appended while Grok runs, so the last line can be partial.
  Drop a trailing line that fails to parse, and re-read on the next (mtime, size) change. Ignore
  temp siblings of `summary.json`.
- **Permissions:** directories are 0700 (owner only), so aigrep must run as the same user.
- **Secrets:** transcripts contain full shell output, file contents read by tools (in `tool_call_update`
  content) and `rawInput`. This is a strong reason to keep aigrep's redaction on.

## Support level

**Recommendation: `full`, provisionally.** Every **Session**/**Message** field aigrep needs is
present in documented, open-source structures. Resume is a documented, stable flag.

Downgrade to `partial` only if a 2.x install shows a different layout. Sources are silent on
whether the 2.0 "Cursor agent harness" changed the on-disk format. The evidence for continuity is:

- the docs still say `GROK_HOME` holds "sessions";
- the 2.0.5 entry says sessions are kept across the switch;
- `grok --resume` and `grok sessions list|search|delete` are unchanged [S5][S6].

Until it is verified, the adapter should raise a Sources warning whenever a session directory lacks
`summary.json` + `updates.jsonl`, or holds unknown top-level files.

## Fixture plan

1. **Hand-built, secret-free fixture now.** Base it on the structures above, under
   `tests/fixtures/grk/.grok/sessions/`:
   - **Session A, short project path** (`%2Ftmp%2Fdemo`):
     - `summary.json` with `head_branch` and `current_model_id`;
     - user and agent chunks split over 3 lines, with the agent text containing a ```` ```rust ````
       block;
     - an `execute` tool_call with its update (shell);
     - an edit tool_call_update with a `diff` item;
     - a `read` tool_call (tool);
     - one `_x.ai/session/update` line;
     - a truncated final line.
   - **Session B, long path:** a hashed directory name plus a `.cwd` file; the project does not
     exist (orphan); `session_kind: "worktree"` with `source_workspace_dir`.
   - **Session C:** `session_kind: "subagent"` with `parent_session_id`.
   - **Decoy:** an empty `session_search.sqlite` file in `sessions/`.
2. **Real capture, to confirm 2.x.** On a machine with Grok Build 2.x:

   ```sh
   export GROK_HOME=$(mktemp -d)
   cd "$(mktemp -d)" && git init -q && git checkout -qb fixture
   grok -p 'Create hello.rs with a main that prints hi, then run `ls`' --output-format json
   grok -p 'Change the message to bye' -c
   ```

   Then copy `$GROK_HOME/sessions/` only. **Exclude `auth.json`** and the rest of `$GROK_HOME`.
   Running headless with `XAI_API_KEY` keeps the real `~/.grok` untouched. Diff the captured layout
   against this note.

## Differences from plan.md and the mock

| Item | plan.md / mock | Verified |
|---|---|---|
| Store path | plan: `~/.grok`. Mock: `~/.grok/sessions` | Correct, but more precise: `$GROK_HOME/sessions/<url-encoded-cwd>/<id>/`. `GROK_HOME` override. Windows `%USERPROFILE%\.grok` |
| Resume | plan: "verify". Mock: `grok --resume {id}` | **Confirmed** `grok --resume {id}` (also `-r`) |
| Format | not stated | Per-session directory with `summary.json` + `updates.jsonl` (ACP JSONL). Not one file per session |
| Mock model `grok-code` | — | Not seen in source or docs. Examples are `grok-build` and `grok-4.6` (illustrative only) |
| Support `full` | full | Keep, pending 2.x verification |
| **Naming / scope** | `cur` = "Cursor", `grk` = "Grok Build" | As of 2026-11-30 the Cursor desktop app is "Grok Build desktop" and the TUI is "Grok Build" [S7]. The **legacy Cursor `agent` / `cursor-agent` CLI** (its own `~/.cursor` chat store, which 2.x resumes via `/resume-cursor` [S6]) is covered by **no** row in the adapter table. This is out of scope here, but should be triaged as a separate ticket. The `cur` display name may also need revisiting |
| Product owner | family xAI | The vendor now brands itself SpaceXAI. Family `xai` still fits |

Sources are silent on:

- the 2.x on-disk layout (the closed source postdates 1.0.45);
- Windows encoding of `C:\…` folder names (by code it is URL-encoded, e.g. `C%3A%5C…`, but this is
  untested upstream: "Windows builds are best-effort" [S1]);
- whether `updates.jsonl` carries any schema version.

## What aioptim's rules need

Added 2026-12-24 for ticket 22. **Not checked on a real session.** The primary source is the open source,
[`xai-org/grok-build`](https://github.com/xai-org/grok-build) at `2bdd1d6` (1.0.45), in `crates/codegen/`:
`xai-grok-shell/src/session/usage_file.rs`, `extensions/notification.rs` and `session/acp_session_impl/`,
`xai-grok-session-events/src/types.rs`, and `xai-grok-tools/src/types/output.rs`. The second-hand one is
[`getagentseal/codeburn`](https://github.com/getagentseal/codeburn) (`1abd53d`, `src/providers/grok.ts`), which
reads sessions up to 1.0.118.

- **Tokens.** Recorded, so Grok Build is in the tokens tier. `usage.json` has `turns[]`, each with `endedAt`,
  `primaryModelId` and `modelUsage`: for each model `inputTokens` (with the cached ones), `outputTokens` (with the
  reasoning), `cachedReadTokens` and `cacheCreationTokens`. The same is in `turn_completed` in `updates.jsonl`, for a
  session without that file. They are per turn, not per call, so findings are weighed with estimates.
- **Subagents.** A turn's sum has what its subagents used. They have sessions of their own (`session_kind`
  `subagent` or `subagent_fork`), for which aioptim counts no tokens.
- **Forks.** A fork copies `updates.jsonl` and `usage.json`. What is not later than its `forked_at` is skipped.
- **Model names.** `grok-4.7-build` is read as `grok-4.7`, which has a price. That they cost the same is second-hand.
- **Calls.** `_meta.streamStartMs` in an update is when the response began, so another one is another call.
- **Tools.** `tool_call` has the name in `title` and the arguments in `rawInput`: `read_file` (`target_file`, `offset`
  from 1, `limit`), `search_replace` (`file_path`, `old_string`, `new_string`), `run_terminal_command` (`command`,
  `is_background`), `grep`, `list_dir`, `task`, and `use_tool` with `tool_name` `<server>__<tool>`. An id that starts
  with `bash-mode-` is a command the user ran.
- **Results.** `rawOutput` has a `type`. `Bash` has `exit_code`, and `status` stays `completed` when it isn't 0.
  `ReadFile` has the `total_lines` of the file, and `GrepSearch` a `match_count`.
- **Times and permission.** In `events.jsonl`: `tool_completed` has `duration_ms` without the wait, and
  `permission_resolved` has `wait_ms`, but only the tool's name. Grok asks for one tool at a time, so the wait is
  given to the next tool of that name.
- **Add-ons.** Not read: a skill used through a slash command is not clearly recorded.

Not read: `agent-host/sessions/` (`usage.json` and `session.sqlite`), which newer versions are said to use for sessions
in the background, and `logs/unified.jsonl`, which is rotated.

To check on a real session: that version 2 still writes this layout; that a fork's copied records keep their times;
that the sum of a turn has its subagents' tokens after a resume too; and the names of the tools.
