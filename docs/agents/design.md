# Design source

`docs/design/*.dc.html` is a local copy of the design artifact: https://claude.ai/artifact/Sg5F5A2CVYG5ekEtdxbPEj (slug `cfe9168f-f100-4ffe-a1e9-426a2182a2b4`).

- `Main.dc.html`: the 132×40 terminal prototype (every screen, modal, glyph, colour, key and piece of copy). Its projects, sessions and numbers are invented.
- `Logos.dc.html`: the logo sheet.
- `canvas.json` and the stills (`Finding`, `Apply`, `Retro`, `Spend`, `Sessions`, `Proof`, `Sources`, `Settings`, `Light`) are not copied: the stills only show `Main` at one screen.

The spec is `.scratch/aioptim/spec.md`, a copy of the doc https://claude.ai/artifact/Cv6TvSKop1N1eZoPSCriCM.

## Mapping to the codebase

| Design                                       | Code                                                            |
| -------------------------------------------- | --------------------------------------------------------------- |
| `v*()` methods (cell geometry, copy)         | `crates/aioptim/src/ui/*` (ratatui), one module per screen |
| `C(k)` colour keys, `theme` / `accent`       | `crates/aioptim/src/theme.rs`                                   |
| `press(k)`, `onKey`, `modal` names           | `press`, `view_key` and `modal_key` in `crates/aioptim/src/app/mod.rs` |
| `commands()`                                 | `crates/aioptim/src/app/palette.rs`; `PREVIEWS` stay in the prototype |
| `H` table (harness chips, tiers)             | `harnesses!` in `crates/aioptim-core/src/model.rs`              |
| `F` list (titles, reasons, fixes)            | `crates/aioptim-core/src/findings/describe.rs` and `setup_rules.rs` |

Grep the local copy when it is current. When the design changed in the artifact, sync it first.

## Artifact tools

The steps below name the built-in Artifact tool. With the `claude-artifacts` MCP server, use:

| Artifact tool                         | `claude-artifacts` MCP                                                                                                      |
| ------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| `read` with only the `url`            | `list_files` with the slug; it also gives the live `version`                                                                |
| `read` with `paths` and `out_dir`     | `read_file` with the slug and `paths`; copy each saved file into `<root>` at its `project/...` path                         |
| `publish` with `root` and `file_path` | `publish_files` with the slug, `base_version`, `mode: "patch"` and one `files` entry per file, `as: "project/Main.dc.html"` |
| a change of a few lines               | `edit_version` with the slug, `base_version`, `path: "project/Main.dc.html"` and `edits`; no local copy needed              |

## Syncing from the artifact

Work in `dist/design/` (`<root>` below): git ignores `dist/`, and `publish_files` attaches only files inside the workspace, so a scratchpad copy can be read but not published.

`docs/design/artifact-version` holds the artifact version the local copy was last synced from. To check whether the local copy is in sync, compare it with the `version` of one `get_artifact` call (cheap): equal means nothing to sync. Different only means maybe: the version also moves when nothing under `project/` changed, so then compare `sha256sum docs/design/*.dc.html` with the same two `project/` entries of one `list_files` call (costly: it also lists every file of the artifact type). Equal hashes: write the live version to `artifact-version`, nothing else to sync.

1. Read only the project files: Artifact `read` with `paths: ["project/Main.dc.html", "project/Logos.dc.html"]` and `out_dir: <root>`.
2. `diff` each against `docs/design/`. The diff of `Main.dc.html` is the spec for the code change.
3. Copy the new files over as they are (the local copy keeps the artifact's `./support.js` script tag), and write the version you read to `docs/design/artifact-version`.

Shortcut after an `edit_version`: when the artifact's live version is the one that edit returned, and the edit was made on the version last synced, apply the same edits to `docs/design/Main.dc.html` instead of steps 1–3, and write the version the edit returned to `docs/design/artifact-version`.

## Changing the design first

The spec decides what aioptim promises (features, commands, what comes in which version); the design decides how it looks and reads. Where the two disagree, the spec wins: fix the design in the artifact first, then the code.

A UI change the design doesn't show yet goes into the artifact before the code (and before `docs/design/`), and the maintainer confirms it there before anything is synced. This includes a UX gap found while resolving a wayfinder ticket. When a spec splits into tickets, that change gets two tickets:

- A **design ticket**: steps 1–3 below. It ends at the publish, with `Status: ready-for-human`, so the maintainer can adjust the design in the artifact. Parallel implementers can't each publish to the one artifact, so there is only ever one.
- A **sync ticket**, blocked by the design ticket: step 4, started only once the maintainer confirms the design. It reads the artifact back, with their adjustments.

The sync ticket blocks the UI tickets that build the change.

A small change made in code first (wording, a label), when the maintainer skips the design-first step: apply the same edit to the artifact with `edit_version` in the same change, so the local copy never runs ahead of the artifact.

1. Artifact `read` with only the `url` above: a publish is refused until the entry page has been read.
2. Artifact `read` with `paths: ["project/Main.dc.html"]` and `out_dir: <root>` (`dist/design/`). The copy lands at `<root>/project/Main.dc.html`; edit it there.
3. Artifact `publish` with that `url`, `root: <root>` and `file_path` the copy's absolute path. Send `project/canvas.json` too only when artboards move or change.
4. Once the maintainer confirms the design in the artifact, sync it to `docs/design/` (all of the section above, reading the artifact afresh), then code it. Never sync a design the maintainer hasn't confirmed.

## Verifying a design change

Before publishing, extract the prototype's script and run `node --check` on it. After publishing, open the artifact and press `:` and go to the changed screen (the commands marked `demo` show states no command opens); check it at 132×40 and in both themes.
