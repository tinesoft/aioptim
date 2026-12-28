# Contributing to aioptim

Thank you for your interest in contributing!

---

## Development setup

aioptim uses a **devcontainer** for a consistent, reproducible environment.

### Prerequisites

- [Docker](https://www.docker.com/)
- [VS Code](https://code.visualstudio.com/) with the
  [Dev Containers](https://marketplace.visualstudio.com/items?itemName=ms-vscode-remote.remote-containers)
  extension

### Getting started

1. Clone the repository:
    ```sh
    git clone https://github.com/tinesoft/aioptim.git
    cd aioptim
    ```
2. Open it in VS Code and click **Reopen in Container** when prompted (or run
   `Dev Containers: Reopen in Container` from the command palette).
3. The post-create script (`.devcontainer/post-create.sh`) installs the pnpm dependencies.
4. The container has Rust 1.96.0, Node 24 and pnpm. The crates themselves build with Rust 1.94
   or newer (`[workspace.package] rust-version` in the root `Cargo.toml`), which CI's "Minimum
   Rust version" job checks. Resolver 3 keeps `cargo update` on dependency versions that support
   it; to check locally, `cargo +1.94 check --workspace --all-targets`.

Without the devcontainer: install Rust (stable), Node 24 and pnpm 10, then run `pnpm install` once
so the git hooks work. `pnpm install` also sets `merge.ff` and `pull.ff` to `only`.

In a new Git worktree, run `pnpm install --prefer-offline` in the worktree first. Its `prepare` step
creates `.husky/_`, which git ignores: without it, git runs no hooks in the worktree (no commitlint,
no tests, no merge-commit guard) and says nothing. Give each worktree its own install rather than a
`node_modules` symlinked from another checkout. Worktrees that Claude Code creates get this from the
`WorktreeCreate` hook in `.claude/settings.json` (`tools/scripts/worktree-create.mjs`).

### Layout

| Path                      | What                                                                           |
| ------------------------- | ------------------------------------------------------------------------------ |
| `crates/aioptim-core`     | The library: adapters, rules, savings, prices, redaction, the database         |
| `crates/aioptim`          | The `aioptim` binary: the command line, the terminal UI and the price download |
| `packages/aioptim`        | The npm shim `@aioptim/cli` (per-platform packages are built at release)       |
| `docs/design`             | The design: `Main.dc.html` (terminal UI prototype), `Logos.dc.html`            |
| `docs/adr`, `GLOSSARY.md` | Decisions and the domain vocabulary (harness, rule, hit, finding, …)           |
| `.scratch/aioptim`        | The approved spec, what is left to build, and notes on each harness's store    |
| `assets`                  | Icons and README images (generated, see "Design")                              |
| `tools/scripts`           | Release packaging, npm publish, icon export, history and test checks           |

---

## Git workflow

This project follows a **develop-based git flow**:

| Branch        | Purpose                                         |
| ------------- | ----------------------------------------------- |
| `main`        | Release-ready code only. Never commit directly. |
| `develop`     | Integration branch. Feature branches land here. |
| `feat/<name>` | New features, branched from `develop`.          |
| `fix/<name>`  | Bug fixes, branched from `develop`.             |

```sh
git checkout develop
git pull
git checkout -b feat/my-feature

# ... make changes ...

git push -u origin feat/my-feature
# Open a PR targeting develop
```

History is linear: no merge commits, on any branch. Rebase your branch onto `develop`
(`git rebase develop`), then fast-forward `develop` to it (`git merge --ff-only`), or rebase-merge
the PR on GitHub. Fast-forward `main` to `develop` with `git push origin develop:main`, never a
merge commit, so `main` keeps the same commits `nx release` reads. Merge commits are refused
locally and checked in CI (`tools/scripts/check-linear.mjs`).

---

## Commit conventions

Commits follow [Conventional Commits](https://www.conventionalcommits.org/), enforced by
[commitlint](https://commitlint.js.org/) in a husky `commit-msg` hook. The `pre-commit` hook
looks for private data, formats staged files (rustfmt, prettier), runs the tests of the projects the staged files affect
(and of those that depend on them; CI runs them all) and refuses to
conclude a conflicted merge. The `pre-merge-commit` hook refuses merge commits. The `post-merge`,
`post-checkout` and `post-rewrite` hooks run `pnpm install --prefer-offline` when a merge, branch
checkout or rebase changes `pnpm-lock.yaml`.

```
<type>(<scope>): <short description>
```

| Type       | When to use                                               |
| ---------- | --------------------------------------------------------- |
| `feat`     | A new feature                                             |
| `fix`      | A bug fix                                                 |
| `chore`    | Build process, dependencies, tooling                      |
| `docs`     | Documentation only changes                                |
| `refactor` | Code restructuring without behavior change                |
| `test`     | Adding or fixing tests                                    |
| `ci`       | CI/CD configuration changes                               |
| `perf`     | A performance improvement                                 |
| `style`    | Formatting/whitespace changes with no code meaning change |
| `build`    | Changes to the build system or external dependencies      |
| `revert`   | Reverts a previous commit                                 |

```
feat(rules): find searches that lead nowhere
fix(adapters): count a streamed response once
docs(readme): document the findings flags
```

Versions and the changelog come from these messages, so pick the type with care: `feat` bumps
the minor version, `fix` and `perf` the patch.

---

## Building

```sh
# Via Nx
pnpm nx build aioptim

# Via cargo
cargo build -p aioptim
cargo build --release -p aioptim    # dist/target/release/aioptim
```

---

## Testing

```sh
pnpm nx run-many -t test                                       # all crates
pnpm nx test aioptim --no-fail-fast                            # one crate, every failing test binary
pnpm nx test aioptim-core --test=rules --args=re_read          # one test file, filtered by name
cargo test --release -p aioptim-core --test perf -- --nocapture # the speed budgets
node --test 'tools/scripts/**/*.test.mjs'                      # the Node scripts in tools/scripts
```

Run tests and lint through Nx rather than plain `cargo`. Nx builds each crate in its own
`dist/target/<crate>` and caches the result; plain `cargo` builds in `dist/target/debug`, so the
next Nx run (the pre-commit hook included) compiles everything again.

Tests drive aioptim through one of three seams and check what a user or a script would see. They
never assert on private functions or SQL. CI enforces the seams: `tools/scripts/check-test-seams.mjs`
fails on a `#[cfg(test)]` module under `crates/*/src`.

1. **The `aioptim-core` facade, on a fake home** (`crates/aioptim-core/tests`). `Transcript`
   (`tests/common/transcript.rs`) writes the session a test needs, record by record, the way Claude
   Code does. Never commit a real session.
2. **The real binary as a subprocess** (`crates/aioptim/tests`), with only the variables a clean
   machine has.
3. **The terminal UI's `App`, drawn on ratatui's test terminal** (`crates/aioptim/tests/tui.rs`).
   `Tui` (`tests/common/tui.rs`) presses keys, clicks on text and reads the screen, on a fake home
   and a fixed clock.

Every screen has an [insta](https://insta.rs) snapshot in each theme: the text, then the colours of
each row. After a change you meant, run the tests with `INSTA_UPDATE=always` and read the diff of
`crates/aioptim/tests/snapshots`. A new adapter changes the snapshots of the sources screen.

Point `AIOPTIM_HOME` at an empty folder when you run aioptim by hand, so your real database stays
untouched. It still reads your real sessions:

```sh
AIOPTIM_HOME=$(mktemp -d) cargo run -p aioptim
```

---

## Linting

```sh
pnpm nx run-many -t lint      # clippy on every target, tests included, -D warnings
cargo fmt --all -- --check    # format check
```

---

## Reviewing

Review each ticket's change as it lands, leaving out fixtures, snapshots and the tracker:

```sh
git diff <base>...HEAD -- . ':!**/tests/fixtures/**' ':!**/tests/snapshots/**' ':!.scratch/**'
```

A change that departs from the spec (`.scratch/<feature>/spec.md`) updates the spec in the same
commit. A trade-off a later contributor might undo, such as a cap that keeps a performance
budget, also gets an ADR in `docs/adr/`.

The repo is public, and its history keeps what a later commit removes. Report what was measured on
real sessions as ratios ("within 2%", "10 of 11"), and leave out costs, token totals and project
names. `tools/scripts/check-private.mjs`, in the pre-commit hook and CI, catches home folders,
secrets and transcripts; numbers are for the reviewer to catch.

Names, comments, docs and user-facing text use the terms in `GLOSSARY.md`, in its meaning. Check
each new name and sentence against the _Avoid_ line of the term it means: "agent" is only the
Role, never the AI coding tool or the MCP host; a type is named after a domain term only when it
models that term (a test rig is not a `Harness`).

---

## Adding a rule

1. Find it in the spec's _Detections_ (`.scratch/aioptim/spec.md`). A rule that isn't there goes in
   the spec first.
2. A rule about what a session did goes in `crates/aioptim-core/src/rules/`. It gets one session's `Timeline` and returns hits:
   a subject, a count, what was wasted and a short label. Name the subject so the same problem
   matches across sessions.
   A rule about the setup (agent files, add-ons, hooks, CI) goes in `findings/setup_rules.rs`. It reads
   the files as they are now, and asks the sessions what they used through facts (ADR 0005).
3. Add its `RuleId`, and its place in `rules::detect`. A tool call belongs to the first rule that
   claims it (ADR 0003). Say in `Hit::text` or `Hit::context` which tokens it counts, so that totals
   count them once.
4. Add its title, its reason and its fix in `findings/describe.rs`. Prefer a check over a line in an agent
   file: the line costs tokens in every session, which is taken off the saving. Write a line as one
   positive instruction. Give the change as `Edit`s; without any, the fix becomes a brief. When the fix is a line, add to `stronger` the check that
   replaces it if it doesn't help. Say in `unit` (`findings/measure.rs`) what the rule counts, for before
   and after.
5. Test it in the `tests/rules*.rs` file of its group: a session that fires it, one just under its limit, and one that must
   stay silent. If the rule can be wrong, make the finding `possible` and say why.
6. Add it to the README's table of rules. A test checks that it is there.
7. Bump `READER_VERSION` in `db.rs`, so sessions already measured are read again.

## Adding a harness

1. Read its notes in `.scratch/aioptim/research/`. They were written for aigrep, so check on a real
   session where tokens, errors, times and line ranges are, and add what you find.
2. Add its row to `harnesses!` in `crates/aioptim-core/src/model.rs`: its code, name and tier, and what
   its sessions record, as Sources shows it.
3. Add an adapter in `crates/aioptim-core/src/adapters/`: `discover` (the store files) and `read`
   (sessions as ordered calls and tool calls). Register it in `REGISTRY`.
4. Leave a field empty when the harness doesn't record it. Never guess.
5. Test it on a fake home, next to the Claude Code tests.
6. Fill in its row of the README's harness table: whether it was checked on real sessions, and what it
   doesn't record. A test compares the table's tiers with the code.
7. Add the harness to `tools/scripts/count-tokens.mjs` and run it on real sessions, as its header
   shows. It counts the store's tokens without the adapter and must give the same numbers.

An adapter only reads: it never writes to, locks or migrates a harness's store. SQLite stores
are read from a snapshot copy.

---

## Design

The TUI is built against the design prototype in `docs/design/Main.dc.html` (every screen,
glyph, colour, key and piece of copy). It is a copy of a design artifact: a UI change goes into
the design first, and the copy is synced once the maintainer confirms it. Where the design and
the spec disagree, the spec wins. See [`docs/agents/design.md`](docs/agents/design.md).

### Icons

The app icons and the README header are generated and committed. Regenerate them with:

```sh
# The logo sheet (docs/design/Logos.dc.html) → assets/icons/* (PNG, .ico, .icns),
# crates/aioptim/wix/icon.ico (exe and MSI icon) and the README header images.
node tools/scripts/export-icons.mjs
```

### Screenshots and demos

The README's screenshots and demo GIFs are drawn by the real terminal UI on a made-up home
(`crates/aioptim/tests/screenshots.rs`), never on real sessions. Regenerate them when a screen they
show changes, and look at them before you commit:

```sh
node tools/scripts/screenshots.mjs    # → assets/images/{screenshots,demo}
```

It needs the JetBrains Mono font and ImageMagick's `magick`.

---

## Dependencies

Every copy of the binary carries the licences of the crates in it. After a change to `Cargo.lock`:

```sh
node tools/scripts/third-party.mjs    # rewrites the second half of THIRD_PARTY_NOTICES.md
```

It stops at a crate that can't be used under MIT, until someone has read its licence. CI fails when
the list is out of date.

---

## Release process

Releases are cut by CI with [Nx Release](https://nx.dev/features/manage-releases) from the
conventional commits:

```sh
pnpm release:dry    # preview the next version and changelog locally; changes nothing
pnpm smoke:npm      # pack the npm packages, install them and run aioptim through npx
```

A crate ships only its own folder, so `LICENSE` and `THIRD_PARTY_NOTICES.md` in each are links to the
root's. A release rewrites the crates' `Cargo.toml` without its comments, so an explanation that must
last goes elsewhere.

The crates and the npm package (`packages/aioptim`) share one version. A `fix` or `feat` commit
releases only when it touches one of them: a change to `tools/scripts` or the workflows alone ships
with the next release, not on its own.

Fast-forwarding `main` to `develop` with `pnpm release:promote` runs
`.github/workflows/release.yml`. The script pushes only when CI passed on that exact `develop` commit
(`--dry-run` checks without pushing). The workflow tests the tree, bumps the
version, writes `CHANGELOG.md`, tags `v<version>`, cross-compiles the binary for every platform,
attests it, uploads it (archives and the Windows MSI) to the GitHub Release, and publishes the
crates to crates.io (`aioptim-core` first) and the packages to npm (one per platform, as
`optionalDependencies` of `@aioptim/cli`, so `npx @aioptim/cli` needs no separate install).

Then it brings the release commit and tag back to `develop` without a merge commit: `develop` is
fast-forwarded to `main`, or, when `develop` has moved on since, a `chore/back-merge-main` PR is
opened to rebase-merge.

The very first release (1.0.0) only runs by hand: **Actions → Release → Run workflow** with
`first_release` ticked. See `tools/scripts/check-release.sh`.

### Trusted publishing

No publish token is stored: npm and crates.io trust `release.yml` itself, in the GitHub environment
`release`, which only `main` can use.

```sh
pnpm release:trust --dry-run    # show what is set up and what is missing
pnpm release:trust              # set it up, check it, then delete the old token secrets
pnpm release:trust --lock       # after a release that used it: make the packages refuse tokens
```

It needs `gh` as an admin of the repo, `npm login` with two-factor authentication, and a crates.io
token with the scope `trusted-publishing`, which it asks for and doesn't store.

A new crate or platform package can't be trusted before it exists: publish its first version by hand
before the release that ships it, then run `pnpm release:trust` again.

`tools/scripts/trusted-publishing.mjs` knows nothing about aioptim: copy the file to use it in
another repo (`--help` lists its options).
