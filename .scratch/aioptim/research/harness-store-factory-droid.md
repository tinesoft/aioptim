# Harness store: Factory Droid (`fdr`)

Research for issue `24-harness-store-factory-droid`. Researched 2026-12-10, against Droid CLI v1.31.0,
the newest version in Factory's changelog on that date.

## Sources and how far to trust them

| # | Source | Kind | Trust |
|---|---|---|---|
| S1 | Droid CLI reference, <https://docs.factory.com/reference/cli-reference.md> (`docs.factory.ai` 308-redirects here) | official docs | high |
| S2 | Factory changelog, <https://docs.factory.com/changelog/release-notes.md> | official changelog | high |
| S3 | Hooks reference, <https://docs.factory.com/reference/hooks-reference.md> | official docs | high for the fields, low for the example path (see below) |
| S4 | Factory's own `session-navigation` skill from `Factory-AI/factory-plugins` (`plugins/droid-evolved/skills/session-navigation`). It is gone from `master` now, so it was read through mirrors: <https://skills.sh/factory-ai/factory-plugins/session-navigation> and <https://www.skills.lc/Factory-AI/factory-plugins/factory-ai-factory-plugins-plugins-droid-evolved-skills-session-navigation-skill-md> | first-party (written by the vendor), read through mirrors | medium-high |
| S5 | `sessionr@4.1.0` (MIT, <https://github.com/yigitkonur/cli-sessionr>): `dist/parsers/factory.js`, `dist/resume.js` and `dist/runners.js`, read from the npm tarball | third-party parser of real stores | medium; the only source that gives field names |
| S6 | SpecStory's Droid CLI integration page, <https://docs.specstory.com/integrations/droid-cli> | third-party docs | medium |
| S7 | aikill's path research, <https://github.com/tinesoft/aikill/blob/develop/.scratch/aikill/research/agent-path-factory-droid.md> | sibling research, docs only, no live install | low for the session path (see Corrections) |

**Local verification:** none. This machine has no `~/.factory` and no `droid` binary.

Factory publishes **no** official schema for session files. S1, S2 and S3 are all silent on the on-disk
format.

## Corrections to earlier assumptions

- **aikill (S7) has the wrong session path.**
  - S7 lists `~/.factory/projects/<project-id>/<session-id>.jsonl`.
  - That path came from the hooks reference (S3). Its `transcript_path` example,
    `/Users/.../.factory/projects/.../session.jsonl`, is a placeholder with elisions and looks copied from
    Claude Code's docs.
  - The vendor's own skill (S4) uses **`~/.factory/sessions/`** throughout, in every `ls`, `rg` and
    `head` command. Two independent readers (S5, S6) agree, and so does the changelog's wording.
  - The adapter must not trust the hook example. If a real install ever shows `projects/`, add it as a
    second glob.
- **The mock (`Main.dc.html`) has the right root, `~/.factory/sessions`.** But sessions sit one level
  deeper, in one folder per project (see below).

## Store location

Layout, from S4 and S5 (S6 confirms the root):

```
~/.factory/sessions/
├── -Users-alice-code-myapp/          # project cwd with every "/" replaced by "-"
│   ├── <uuid>.jsonl                  # transcript
│   └── <uuid>.settings.json          # per-session sidecar: model, tokens, duration, autonomy
└── -Users-alice-code-api/
    └── ...
```

- **Per-directory layout since CLI v0.26.7** (2025-11-19). S2: "Sessions are now stored per directory and
  automatically switch to the correct working directory when loaded."
  - **Sources are silent** on where older sessions are stored. They may be flat files directly under
    `sessions/`.
  - The adapter should also glob `~/.factory/sessions/*.jsonl` and accept what it finds.
- **macOS and Linux:** `~/.factory/sessions/*/*.jsonl` (S4, S5).
  - No XDG or `Library/Application Support` location is documented for sessions.
  - `/Library/Application Support/Factory/` and `/etc/factory/` (S7) hold admin-managed enterprise
    settings, not sessions.
- **Windows:** `%USERPROFILE%\.factory\sessions\` is **inferred**, not documented.
  - S7 places the `.factory` root under `%USERPROFILE%`.
  - S2 shows that Windows sessions are saved: v0.223.0 fixed "session saving on Windows", and v0.143.0
    fixed "home directory resolution on Windows".
  - **Sources are silent** on how a Windows cwd such as `C:\Users\x\proj` is encoded into a folder name.
    Do not decode folder names on Windows; use the `cwd` field.
- **WSL:**
  - From WSL, a Windows-side store is at `/mnt/c/Users/<user>/.factory/sessions/`.
  - A Droid installed inside WSL keeps its own store at the distro's `~/.factory/sessions/`.
  - S2 v1.30.0: "A session in a WSL folder now opens in that distribution". So a Windows-side store can hold
    sessions whose `cwd` is a WSL path, and the orphan check for those must run against the distro.
- **Env-var override:** S5 honours `FACTORY_HOME`, which replaces `~/.factory`.
  - **No Factory source documents this variable.** S2 documents only `FACTORY_LOG_FILE` and
    `FACTORY_DISABLE_KEYRING` (v0.57.5).
  - Support `FACTORY_HOME` as an extra root, but mark it unverified.
- **Project-local stores:** none for sessions. `<repo>/.factory/` holds only settings, hooks, MCP config,
  skills and droids (S7; S2 v0.27.2 and v0.58.0).
- **Caveats for the index:**
  - **Retention:** a retention policy can auto-delete sessions (S2 v0.93.0, v0.203.0).
  - **Archiving:** archived sessions stay on disk. S1: archiving "hides a session from your session lists
    without deleting any data". **Sources are silent** on where the archived flag is stored.
  - **Cloud sync:** cloud sync exists (S2 v0.164.0, v0.182.0). Cloud-only sessions are out of scope,
    because aigrep is local-only.
  - **Droid's own index:** `/sessions` uses "an index" (S2 v0.77.0). **Sources are silent** on where it
    lives. Ignore it and walk the `.jsonl` files.

## Format and schema

The transcript is JSONL with one event per line, and its content blocks follow the Anthropic Messages
shape. sessionr's `sources.md` puts it as "JSONL (Anthropic-style content blocks) + sidecar
`.settings.json`".

The field names below come from S5's parser. S4 confirms the shape:

- The first line holds the metadata: session ID, title and working directory. Its exact key `.title`
  appears in S4's `head -1 … | jq -r '.title // "Untitled"'`.
- Later lines carry `"role": "user"` or `"role": "assistant"` messages and tool calls.

| `type` | fields used | meaning |
|---|---|---|
| `session_start` | `id`, `title` (S5 also tries `sessionTitle`), `cwd` | header, the first line (S4) |
| `message` | `timestamp`, `message.role` (`user` / `assistant`), `message.content[]` (blocks), `message.visibility` (`"hidden"` marks injected system reminders and context) | one turn |
| `todo_state` | none | todo-list scaffolding; skip |
| `compaction_state` | none | compaction summary; skip, or index as an agent message |

**Content blocks:**

- `text`
- `tool_use`: `id`, `name`, `input`
- `tool_result`: `tool_use_id`, content, `is_error`
- thinking blocks. S2 v0.57.10: "Thinking and reasoning fields now preserved".

**The `<uuid>.settings.json` sidecar** (S5, S4):

- `model`
- `tokenUsage.{inputTokens,outputTokens,cacheReadTokens,cacheCreationTokens,thinkingTokens}`
- duration (or active time) and autonomy mode. S4 names both, but **sources are silent** on their key
  names.

**Schema version marker:** **none is documented.**

- The format grows by adding fields. S2 v1.0.0: "Saved sessions now keep their messages readable when an
  update adds new fields to them".
- Parse leniently, and ignore unknown keys and unknown `type` values.
- Raise an adapter warning only when a file has neither a `session_start` line nor any parseable `message`
  lines.

**One session** is exactly one `.jsonl` file, plus an optional `.settings.json`. Forks are separate
sessions with their own ids (S1: `--fork`, `/fork`). **Sources are silent** on how a fork records its
parent.

## Field mapping to `Session` / `Message`

| aigrep field | source |
|---|---|
| `id` | `session_start.id`, else the file stem (S5) |
| `project` | `session_start.cwd`. Last resort: decode the folder name (`-a-b-c` → `/a/b/c`). The decode is lossy, because real dashes in a path are ambiguous. |
| `project_exists` (orphan) | `Path::exists(cwd)`. For WSL-path sessions in a Windows store, check inside the distro. |
| `branch` | **Sources are silent.** None of them shows a branch field; S2 mentions only a branch picker and a branch shown in the footer. Use `None` until a real file shows otherwise. |
| `model` | the sidecar's `model`. The model can change mid-session (`/model`); **sources are silent** on whether the model is recorded per message. |
| `started` / `duration` | the first and last `timestamp` across all lines (S5), or the sidecar's duration once its key is known |
| `Message.role` | user `text` → User. Assistant `text` → Agent. `tool_use`/`tool_result` → Tool, except: a shell tool → Shell, and `Edit`/`Create`/`ApplyPatch` → Diff. Fenced code in text → Code. Drop `visibility:"hidden"` lines. |
| `files_touched` | `tool_use.input.file_path` for `Edit`, `Write`, `Create` and `NotebookEdit`. For `ApplyPatch`, the patch string is at `input.input`; match `*** (Add\|Update\|Delete) File: <path>` (S5). |
| shell command and output | **Sources are silent** on the shell tool's name and input key; S5 does not special-case it. Take both from the fixture, then map the command to Shell text and its `tool_result` to `shell_output`. |
| `diff_lines` | the `ApplyPatch` body, or `Edit`'s old and new strings. **Sources are silent** on `Edit`'s input keys other than `file_path`. |

## Resume

- **`droid --resume {id}`**, alias `-r`.
  - S1: "Resume a session (defaults to last modified)".
  - The flag dates from v0.22.9. Droid prints the resume command on exit (S2 v0.22.9, v1.26.0).
- **It must be run from the project directory.**
  - S2 v1.21.0 (2026-11-25): "Starting a session with an id saved in another folder is now refused instead
    of moving it."
  - S2 v0.250.0: opening a session from another folder first asks the user to trust that folder.
  - So the effective command is `cd {project} && droid --resume {id}`, which is what aigrep's `r` does
    anyway.
- **Headless alternative:** `droid exec -s {id} "<prompt>"` (S1; S5 `runners.js`). Inside `droid exec`,
  `-r` means `--reasoning-effort` (S1).
- **Related:**
  - `--fork {id}` resumes into a new copy.
  - `--resume --last` reopens the latest session in the current folder (S2 v0.211.0).
- **plan.md's "verify" resolves to `droid --resume {id}`, run from the project directory.**

## Read-only safety

- The transcripts are plain append-only JSONL files, not SQLite or LevelDB, so there is no WAL and no lock
  file.
  - **Sources are silent** on any locking; none of S1 to S6 mentions a lock.
- Open files read-only, and never rename or touch them.
- Tolerate a truncated last line while Droid is writing.
- Split lines on `\n` only. S2 v0.232.0 mentions "unusual line separator" characters inside saved history.
- The settings file is written atomically (S2 v0.53.0). It is an inference that this also covers the
  per-session sidecar.
- Debounce the `notify` watcher, because Droid appends once per event.

## Support level

The evidence supports **experimental** for now, as plan.md has it.

- **For a higher level:**
  - The format is simple JSONL with Anthropic-style blocks, close to what the Claude Code adapter already
    reads.
  - A working third-party parser exists (S5).
  - Resume by id is documented.
- **Against it:**
  - There is no official schema.
  - The branch, shell-tool and duration keys are unknown.
  - No local store was available to verify against.

**Recommendation:** ship it as **experimental**. Promote it to **full** once a real fixture confirms
`session_start` and `message`, plus the shell and edit tool shapes. Resume and all the core fields would
then be covered.

## Fixture plan

1. On a throwaway machine or container, install Droid pinned to a version (S1 shows
   `droid update --version <x>`), and log in or configure a BYOK model.
2. In an empty temp repo `/tmp/fdr-fixture` on branch `fixture`, run one interactive session that covers
   every role:
   - a user prompt
   - an agent reply containing a fenced code block
   - a file read (tool)
   - a shell command such as `ls` (shell)
   - an `Edit` plus an `ApplyPatch` or `Create` (diff)
3. Run a second session and `/fork` it, to capture the fork metadata.
4. Run a third session in `/tmp/fdr-fixture2`, then delete that folder, to get an orphan.
5. Copy `~/.factory/sessions/-tmp-fdr-fixture*/` into the adapter's test fixtures directory, under
   `fdr/sessions/`.
6. Scrub the copy:
   - Replace home paths with `/home/user`.
   - Drop org and auth ids.
   - Run aigrep's redactor over it.
   - Hand-check the `visibility:"hidden"` lines for machine-specific data.
7. Add two hand-written files to test lenient parsing: a legacy flat `sessions/<uuid>.jsonl`, and one
   containing an unknown `type`.

## Open questions (sources silent)

1. Is there a git branch field?
2. What are the shell tool's name and its input and output keys?
3. What are the duration and autonomy key names in `.settings.json`?
4. How are folder names encoded on Windows, and how were sessions laid out before v0.26.7?
5. Is `FACTORY_HOME` real?
6. How are archived and forked sessions marked on disk?

## What aioptim's rules need

Added 2026-12-24 for ticket 14. **Not checked on a real session.** Droid is closed source. The sources
are its documentation (`docs.factory.com`, hooks and subagents pages) and tools that read real
sessions: `sageox/ox` (`cmd/ox-adapter-droid`, with a scrubbed session of droid 0.126.0),
`ain3sh/droid-session-explorer`, `specstoryai/getspecstory`, `ccusage`, `tokscale`, and the format notes
in `empathic/toolpath` pull request 366, taken from the 0.242.0 binary.

- **Tokens.** One running sum per session, `tokenUsage` in `<session>.settings.json`. aioptim counts it for
  the session and never spreads it over the calls, so findings about one call's tokens are weighed
  with estimates only. `inclusiveTokenUsage` adds the subagents, which have sessions of their own: it is
  not read. `thinkingTokens` is not counted, because nothing says whether it is in `outputTokens`.
- **Model.** `message.modelId` on newer responses. The settings' `model` is the last one chosen, or
  `auto`. When the responses name more than one, the sum has no model, and so no price.
- **Tools.** `Read`, `LS`, `Grep`, `Glob`, `Edit`, `Create`, `ApplyPatch`, `Execute`, `Task`; MCP tools are
  `<server>___<tool>`. `Execute` has `command`; `Read`, `Edit` and `Create` have `file_path`.
- **Errors.** `is_error` on the `tool_result`. `Execute` output ends with `[Process exited with code N]`,
  also when `is_error` is false. A call the user stopped says `cancelled by user`.
- **Times.** Only those of the messages, so a command's time includes the wait for permission.
- **Not prompts.** `message.visibility` `llm_only` or `user_only`, and text in `<system-reminder>`.
- **Subagents.** `callingSessionId` in `session_start`, or in a tag's `metadata` in the settings.

To check on a real session: whether a fork copies its parent's messages with their ids, and its
`tokenUsage` too (the tokens would count twice); whether `inputTokens` leaves out the cached ones; whether
`outputTokens` has the thinking in it; what `Read`'s `offset` counts from, and the name of `Execute`'s
background flag (`fireAndForget` is assumed); and whether `FACTORY_HOME` moves the store (it is not
read, because no documentation has it).
- **Later rules.** An edit has `old_str` and `new_str`, or `old_string` and `new_string`; `ApplyPatch` has the
  patch. That an empty search starts with `No matches found` or `No files found` is a guess: no reader shows one.
- **Add-ons.** aioptim doesn't read this harness's own setup yet, so it doesn't note which it used.
