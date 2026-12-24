# Research: Aider (`aid`) store, format and resume

Ticket: `.scratch/aigrep/issues/20-harness-store-aider.md` · Type: research

## Sources and method

- **Primary source: the Aider source code**, `Aider-AI/aider` cloned at commit
  [`5dc9490`](https://github.com/Aider-AI/aider/tree/5dc9490bb35f9729ef2c95d00a19ccd30c26339c)
  (2026-05-22, `__version__ = "0.86.3.dev"`). Citations below are written `A/<path>#L<n>`, where
  `A/` = `https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/`.
- **Official docs**, kept in the same repo: `aider/website/docs/config/options.md`,
  `aider_conf.md`, `dotenv.md` and `faq.md` (published at aider.chat/docs/config/options.html and
  so on).
- **Changelog**: `A/HISTORY.md`.
- **Real store sample**: `A/tests/fixtures/chat-history.md`. This is the Aider maintainer's own
  `.aider.chat.history.md`: 99,961 lines and 1,133 sessions, from 2024-05 to 2024-08, licensed
  Apache-2.0.
- **Starting point**: aikill's
  [`agent-path-aider.md`](https://github.com/tinesoft/aikill/blob/develop/.scratch/aikill/research/agent-path-aider.md).
  I re-checked it against the source. It has one error, listed under *Differences*.
- **No local store was available.** Aider is not installed in this environment, and no
  `.aider.chat.history.md` exists on this machine. Every claim below comes from the source code, the
  docs or the upstream fixture.

## TL;DR

| Topic | Finding |
|---|---|
| Store | **One store per project, none global.** The file is `<git root>/.aider.chat.history.md`, or `<cwd>/.aider.chat.history.md` when there is no git repo. This is the same on every OS. |
| Overrides | `--chat-history-file PATH`, `AIDER_CHAT_HISTORY_FILE`, `chat-history-file:` in `.aider.conf.yml` (home, git root or cwd), or `.env` |
| Format | Append-only Markdown. Encoding is set by `--encoding` (default utf-8). There is no schema or version marker. |
| Session boundary | The line `# aider chat started at YYYY-MM-DD HH:MM:SS`, written once per process start. The time is local and has no zone. |
| Roles | `#### ` marks a user line, `> ` marks aider's own tool output, and every other line is the agent (the LLM's reply) |
| Resume | `aider --restore-chat-history`, run in the project. **It restores the whole file (all sessions), not one session.** There is no session id. |
| Locking | None. Every write opens the file in append mode, writes and closes it. Reading is safe. |
| Support | **partial**: confirmed |

## 1. Store location

Aider has **no global session store**. `~/.aider/` holds only caches, analytics, `installs.json`
and `oauth-keys.env`, and no conversations. This matches aikill's research and the source:
`A/aider/main.py#L370`, `A/aider/main.py#L1185` and `A/aider/analytics.py#L139`.

The default chat history path is set in `A/aider/args.py#L270-L288`:

```python
default_chat_history_file = (
    os.path.join(git_root, ".aider.chat.history.md") if git_root else ".aider.chat.history.md"
)
```

`git_root` is `git.Repo(search_parent_directories=True).working_tree_dir`
(`A/aider/main.py#L60-L66`). In practice:

- **Inside a git repo**, the file is at the **repo root**, even when aider is started from a
  subfolder.
- **Outside a git repo**, the path is the relative `.aider.chat.history.md`, so the file lands in
  the cwd.
- **Wrong first guess at the repo.** `main()` calls itself again with the correct root
  (`A/aider/main.py#L717-L720`).

| OS | Default store |
|---|---|
| macOS | `<project>/.aider.chat.history.md` |
| Linux | `<project>/.aider.chat.history.md` |
| Windows | `<project>\.aider.chat.history.md` (built with `os.path.join`, same rule) |
| WSL, Windows-side store | `/mnt/<drive>/…/<project>/.aider.chat.history.md`. aigrep finds it only if a configured root covers `/mnt/c/…`. Files written by native-Windows aider use **CRLF** (see §2). |

**Overrides** (docs: `options.md` section "History Files"; `aider_conf.md#L203-L207`;
`dotenv.md#L178-L179`):

- `--chat-history-file PATH`, `AIDER_CHAT_HISTORY_FILE`, or `chat-history-file:` in any
  `.aider.conf.yml`. Aider looks for that config file in the home directory, the git root and the
  cwd (`A/aider/main.py#L464-L477`). The value can be any path or file name.
- A relative override is resolved against the **process cwd**, not the git root. This follows
  from `Path(chat_history_file)` in `A/aider/io.py#L318-L319`; the docs do not say so.
- An absolute override in `~/.aider.conf.yml` makes **every project write to one shared file**.
  Each session is then identified only by its command line and its `Git repo: …` announcement
  (§3), and neither gives an absolute project path.
- Two related files are not needed:
  - `--input-history-file` (`.aider.input.history`) holds only the typed prompts.
  - `--llm-history-file` is off by default. It is a raw LLM log with `ROLE <iso-ts>` lines
    (`A/aider/io.py#L754-L765`). When the user has enabled it, it could supply per-turn
    timestamps.

**Discovery.** The glob `**/.aider.chat.history.md` under the configured roots (from plan.md)
finds the default case. It misses renamed files, and the sources offer no cheap way to find
overrides. A reasonable extra step is to read `chat-history-file:` from `~/.aider.conf.yml` and
`AIDER_CHAT_HISTORY_FILE` from the environment, and add those paths. This is an aigrep design
choice, not something Aider specifies.

## 2. Format

The writer is `InputOutput.append_chat_history` (`A/aider/io.py#L1117-L1136`):

- **One open per write.** Each call opens the file with
  `open("a", encoding=self.encoding, errors="ignore")`, writes and closes it. There is no lock,
  temp file or rename.
- **Line endings.** The file is opened in text mode with the default newline setting, so
  **native Windows writes `\r\n`**. `--line-endings` applies to edited source files only.
- **Trailing spaces.** `blockquote=True` adds the `"> "` prefix, and `linebreak=True` adds a
  Markdown hard break (`"  \n"`). As a result **almost every line ends in two spaces**, which the
  parser must strip.
- **No schema or version marker.** The only version hint is the `> Aider vX.Y.Z` announcement in
  each session.

### Session boundary

`InputOutput.__init__` writes `"\n# aider chat started at {%Y-%m-%d %H:%M:%S}\n\n"` using
`datetime.now()`, which is **local naive time** (`A/aider/io.py#L335-L336`).

**Empty sessions.** One process can write **more than one header**. The fallback to non-pretty
output calls `io = get_io(False)` (`A/aider/main.py#L580-L587`), and the wrong-repo recursion
(`#L717-L720`) starts over. The parser must therefore **drop or merge sessions that have no
user or agent message**. In the upstream fixture, only **679 of 1,133** headers have at least one
`#### ` line after them.

**The boundary regex must be exact and anchored:**
`^# aider chat started at \d{4}-\d\d-\d\d \d\d:\d\d:\d\d\s*$`. Do **not** split on any `# `
line. Agent replies are written verbatim, and the fixture contains lines such as
`# Store pending prompts` and `# Create an instance of InputOutput` inside code. Aider's own
reader, `split_chat_history_markdown`, simply skips all `# ` lines (`A/aider/utils.py#L148-L190`).

### Line kinds

| Prefix | Written by | Meaning | aigrep role |
|---|---|---|---|
| `# aider chat started at …` | `io.py#L336` | Start of a session | (boundary) |
| `#### text` | `user_input` (`io.py#L775-L789`) | A user prompt. In a multi-line prompt **every** line starts with `#### `; the lines are joined with `"  \n#### "`. An empty prompt is written as `#### <blank>`. | **User** |
| `#### /cmd …`, `#### !cmd` | same | Slash commands. `/run X` and `!X` run a shell command. | User, or **Shell** for `/run` and `!` |
| `> text` | `tool_output`, `tool_warning`, `tool_error`, `confirm_ask` (`io.py#L895-L999`) | Aider's own output: announcements, `Added X to the chat.`, `Applied edit to <path>`, `Commit <hash> <msg>`, `Running <cmd>`, lint and test output, and confirmation questions with the answer, e.g. `Run shell command? (Y)es/(N)o [Yes]: y` | **Tool** (special cases in §3) |
| anything else | `ai_output` (`io.py#L793-L795`), called from `base_coder.py#L1828-L1834` | The LLM's reply, written verbatim. A function-call reply is written as `json.dumps(args)`. | **Agent**, with fenced blocks as **Code** and edit blocks as **Diff** |

**Session prelude.** Each session opens with:

1. The **command line**, from `io.tool_output(cmd_line, log_only=True)`
   (`A/aider/main.py#L749-L751`). `scrub_sensitive_info` masks API keys first.
2. The **announcements**, from `get_announcements` (`A/aider/coders/base_coder.py#L207-L290`):
   - `Aider v…`
   - `Model:` or `Main model: <name> with <fmt> edit format…`
   - `Weak model:` and `Editor model:`
   - `Git repo: <relpath to .git> with N files`, or `Git repo: none`
   - `Repo-map: …`
   - `Added <file> to the chat.`

A real example from the fixture:

```
# aider chat started at 2024-08-21 16:08:45

> /Users/gauthier/Projects/aider/.venv/bin/aider --lint --commit  
> Aider v0.51.2-dev  
> Main model: claude-3-5-sonnet-20240620 with diff edit format, prompt cache, infinite output  
> Weak model: claude-3-haiku-20240307  
> Git repo: .git with 308 files  
> Repo-map: using 1024 tokens, files refresh  
> Commit 99f330f fix: Improve formatting of file list and edit format in input prompt  
```

The announcements are **repeated mid-session** after `/chat <mode>` or `/model`, because these
commands create a new Coder. The model can therefore change within one session.

## 3. Fields aigrep needs

| `Session` / `Message` field | Available? | How |
|---|---|---|
| `id` | **No native id** | Synthesize one, e.g. `hash(canonical source_path) + ":" + header timestamp`, adding `#n` when two headers share a timestamp. The file is append-only, so the header's byte offset is also stable unless the user edits the file. |
| `project` | Derived | The parent directory of the history file in the default case: the git root, or the cwd without git. With an override there is no reliable source. The `Git repo: <rel>` path is relative to the launch cwd (`repo.get_rel_repo_dir`, `A/aider/repo.py#L320-L324`), and the cwd itself is never logged. The command line records `argv`, not the cwd. |
| `project_exists` (orphan) | Nearly always true | By default the file sits **inside** the project, so deleting the project deletes the store too. An orphan can only arise when the file was overridden to a path outside the project. |
| `branch` | **Not recorded** | The sources are silent. Aider never writes the branch to this file. Reading the project's HEAD now would describe today's state, not the session's, so leave it `None`. |
| `model` | Yes (text) | From `> Model: X with …` or `> Main model: X with …`. Take the first in the session, or the last if mid-session switches should win. |
| `started` | Yes | The header timestamp. It is local naive time, so interpret it in the machine's zone. |
| `duration` | **Approximate only** | No message has a timestamp, and the sources say nothing about an end time. Use `next header − this header`, or for the last session `file mtime − header`. Both overestimate. |
| `Message.ts` | **Not recorded** | Use the session start, or interpolate. The optional `--llm-history-file` has per-call ISO timestamps. |
| role user / agent | Yes | `#### ` lines / plain lines (§2) |
| role tool | Yes | `> ` lines |
| role shell | Partial | **Only the commands are logged, not their output.** Commands appear as `#### /run X`, `#### !X`, and `> Running X` for commands the LLM suggested (`base_coder.py#L2470-L2476`). `run_cmd` prints straight to the terminal (`A/aider/run_cmd.py`), and `cmd_run` logs only `Added N lines of output to the chat.` (`commands.py#L1013-L1034`). Lint and test failures are the exception: they are logged as `> ` lines. |
| role diff | Partial | No real diff is logged: in pretty mode `/diff` runs `git diff` to the terminal (`commands.py#L657-L690`). The LLM's **edit blocks** inside agent text can be shown as Diff instead: `<<<<<<< SEARCH` / `=======` / `>>>>>>> REPLACE` with the file name on the line before (the diff format; 789 in the fixture), ```` ```diff ```` (udiff), or whole-file fences. |
| role code | Yes | Fenced blocks in agent text, with the language from the fence info string |
| `files_touched` | Yes | From `> Applied edit to <path>` (`base_coder.py#L2334`; 413 in the fixture) and `> Added <path> to the chat.`. Paths are relative to the git root. |
| commits | Bonus | `> Commit <hash> <msg>` (`A/aider/repo.py#L313`; 668 in the fixture) |

## 4. Resume

**The flag.** `--restore-chat-history` / `--no-restore-chat-history`, environment variable
`AIDER_RESTORE_CHAT_HISTORY`, default False (`A/aider/args.py#L289-L294`, `options.md`). It was
added in v0.39: "Added `--restore-chat-history` to restore prior chat history on launch, so you
can continue the last conversation" (`A/HISTORY.md#L1171`).

**What it restores** (`A/aider/coders/base_coder.py#L519-L523`):

```python
if not self.done_messages and restore_chat_history:
    history_md = self.io.read_text(self.io.chat_history_file)
    if history_md:
        self.done_messages = utils.split_chat_history_markdown(history_md)
        self.summarize_start()
```

- **It reads the whole file**, i.e. every session ever recorded for the project.
- **Session headers are ignored.** `split_chat_history_markdown` skips every `# ` line. It keeps
  `#### ` lines as user turns and plain lines as assistant turns, and drops `> ` tool lines
  (`include_tool=False`).
- **Large histories are summarized.** If the result exceeds `max_chat_history_tokens` (1k to 8k),
  the weak model summarizes it in the background (`summarize_start`).
- **So it restores the project's conversation as a whole, not one session.** It is flattened and
  possibly summarized. **There is no way to resume a specific session by id.**
- The file is read **after** the new session's header is written, because `InputOutput` is
  constructed first. That header is skipped anyway.

**Recommended aigrep command**, run from the project directory:

```
cd {project} && aider --restore-chat-history --chat-history-file {source_path}
```

Passing `--chat-history-file` explicitly makes resume work even when the store was found at a
non-default path, or when the cwd's git root would resolve to a different file. Every session in
a file resumes the same way, so the UI should say so, e.g. *"restores this project's full Aider
history (all sessions)"*.

## 5. Read-only safety

- **No locks.** There is no WAL and no database. The writer opens, appends and closes for every
  line (`io.py#L1128-L1136`), so aigrep can open the file read-only at any time.
- **Partial last line.** While aider is writing, the last line may be incomplete. Treat a final
  line without a newline as pending and parse it on the next pass.
- **Incremental indexing.** The file is append-only. Keep the byte offset of the last complete
  session header and re-parse from there when the file grows. If the size **shrinks** or the head
  of the file changes, re-parse it fully: the user may have truncated or edited it (the FAQ even
  suggests copying excerpts from it, `faq.md#L343`).
- **Deleted projects.** When a project folder is deleted, its store goes with it. Keeping the
  indexed sessions as orphans is a product decision (GLOSSARY: orphans "stay searchable").
- **Encoding.** Decode as UTF-8 with replacement. Aider writes in whatever `--encoding` is set,
  with `errors="ignore"`, so non-UTF-8 files are possible but rare.
- `/clear` and `/reset` clear only in-memory state (`commands.py#L411-L443`). They never rewrite
  the file.

## 6. Support level

**`partial` is correct**, as plan.md says.

- **Recoverable:** user and agent text, model, start time, commits and files touched.
- **Missing, which rules out `full`:**
  - no session id;
  - no per-message timestamps;
  - no branch;
  - no shell output;
  - no real diffs;
  - sessions are split on a text header;
  - resume works per project, not per session.

## 7. Fixture plan

- **A. Hand-written (recommended for unit tests).** About 60 lines in the exact writer format from
  §2, covering:
  1. an empty session: a header only, plus a duplicate header right after it;
  2. a session with the command line and announcements, a multi-line `#### ` prompt, an agent reply
     with a ```` ```python ```` fence and a SEARCH/REPLACE block, `> Applied edit to src/app.py`,
     `> Commit abc1234 feat: …`, `#### /run cargo test`, and `> Running make`;
  3. a session with `/chat ask` (so the model is announced again mid-session) and an agent line
     `# Not a header` inside a fence.

  Add a CRLF copy for the Windows/WSL case. The fixture is secret-free by construction.
- **B. Trimmed upstream sample.** Take about 3 sessions from `A/tests/fixtures/chat-history.md`
  (Apache-2.0; keep the attribution). This is real data, but it contains local paths
  (`/Users/gauthier/...`). Check it with aigrep's redaction before committing.
- **C. Live recording.** Run `aider --model <cheap>` in a throwaway repo. This needs an API key and
  the network, so it does not belong in CI. Use it only to refresh fixture A if the format changes.

## Differences from plan.md, the mock and aikill

1. **plan.md resume entry and mock `res:'aider --restore-chat-history'`.** The command is right,
   but it takes **no `{id}`** and does **not** restore one session: it restores the whole
   per-project file, flattened and possibly summarized. `AdapterInfo.resume` is documented as an
   `"{id}" template`, so it needs `{project}` / `{source_path}` placeholders or explicit
   per-project semantics. Recommended:
   `aider --restore-chat-history --chat-history-file {source_path}`, run in `{project}`.
2. **Discovery glob `**/.aider.chat.history.md` (plan.md and mock).** It is right for the default
   case. It misses stores renamed with `--chat-history-file`, `AIDER_CHAT_HISTORY_FILE` or
   `.aider.conf.yml`. One file holds **many sessions**, so the mock's per-store `sess:` count must
   count headers that have content, not files.
3. **Support level `partial`.** Confirmed.
4. **aikill's research is wrong about headers.** It says the file uses "`#### <timestamp>` session
   headers". In fact the session header is `# aider chat started at <ts>`, with one `#`, and
   `#### ` marks **user prompts**. aikill also implies that project files follow the
   home → git root → cwd lookup. For the chat history that lookup does not apply (it is for config
   files): the default is the git root, else the cwd.
5. **Where the sources are silent:** branch, per-message timestamps, session end time and the
   launch cwd. Aider records none of these in this file.

## What aioptim's rules need

Added 2026-12-24 for ticket 23, from the same source commit (`5dc9490`). **Not checked on a real session of
this machine.** The upstream sample, `tests/fixtures/chat-history.md`, was read whole: every `> Tokens:` line in it
is counted. It isn't committed here.

- **Tokens.** This note missed them. After each message Aider writes `> Tokens: 11k sent, 5.0k cache hit, 2.1k
  received. Cost: …` (`base_coder.py`, `calculate_and_show_tokens_and_cost` and `show_usage_report`), and
  `tool_output` puts it in the file. So Aider is in the tokens tier. The numbers are rounded to 2 digits or to
  thousands (`utils.py`, `format_tokens`); older versions wrote them whole, as `1,278`, and `cached` for `cache hit`.
  A message that took several calls has one line. When the provider gives no count, Aider estimates it, and the
  line doesn't say so.
- **Cached tokens.** `sent` adds what was written to the cache. Whether it has what was read from the cache depends on
  the provider and the version of `litellm`. aioptim takes the cached ones out of `sent` unless there are more of
  them than were sent. This is a guess: when it is wrong, the fresh input is too low.
- **Prompts.** Aider ends its own lines with two spaces, and a title the model wrote (`#### …`) has none. This tells
  them apart. `/ask`, `/code`, `/architect` and `/context` carry a prompt; `/clear` and `/reset` empty the context.
- **Edits.** `> Applied edit to <path>`, with the texts from the `SEARCH`/`REPLACE` blocks of that file in the reply
  before it. The other edit formats give the file only.
- **Commands.** `> Running <command>` is one the model asked for. Its result and its time aren't recorded. `/run` and
  `!` are the user's own, and are left out.
- **Times.** Only the start of a session, in local time. The end of the last one is when the file was written.
- **Reads and add-ons.** Not recorded.

**Finding the files.** A search of the home folder would be slow, so there is none. aioptim looks in the current
folder, in every project another session was in, and in the folders above them, because Aider writes at the root of
the repo. It also reads `AIDER_CHAT_HISTORY_FILE` and `chat-history-file:` in `~/.aider.conf.yml`. A project where only
Aider was used is found once aioptim runs in it, and is known from then on. Not found: a file moved with the
command line, `.env` or a project's own config.

To check on a real session: the cached tokens of a current version with Claude, and what a long session shows.
