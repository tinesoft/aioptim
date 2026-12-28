# 08: Docs, packaging, release dry run

**What to build:** Everything a first public release needs.

See the [spec](../spec.md).

**Blocked by:** 04, 05, 06

**Status:** ready-for-human

- [x] README screenshots drawn by the real UI
- [x] `pnpm release:dry` and the npm smoke test pass
- [ ] Publishing set up for crates.io and npm

## Comments

The workflow, the scripts and the packages are ready, and nothing was published. The third box stays open:
the accounts, the secrets and the first release are the maintainer's.

**Checked, without publishing.** In a throwaway clone with no remote, `check-release.sh` cut 1.0.0, then
released nothing without a new commit, then 1.0.1 after a `fix`. Both crates package and build from what they
ship (`cargo package --workspace`). The six npm packages pack, with a stand-in binary for the other platforms.
**Not checked:** the workflow itself, which has never run, and the binaries for macOS, Windows and x64 Linux.

**What the maintainer has to do**, in this order. On 2026-12-24 the repo had no `main` branch and no secrets,
and `aioptim`, `aioptim-core` and `@aioptim/cli` were free:

1. crates.io: sign in with GitHub, verify the email address, and create an API token with the scopes
   `publish-new` and `publish-update`. Then `gh secret set CARGO_REGISTRY_TOKEN -R tinesoft/aioptim`.
2. npm: create the organization `aioptim` (free, public packages), which owns the scope `@aioptim`. Create a
   granular access token that can read and write its packages and skips two-factor authentication. Then
   `gh secret set NPM_TOKEN -R tinesoft/aioptim`.
3. GitHub, Settings → Actions → General: tick "Allow GitHub Actions to create and approve pull requests". It is
   off, and the back-merge into `develop` opens one when `develop` has moved on.
4. Done on 2026-12-25: the README has the installs, and no longer says that aioptim isn't published. They work
   only once 1.0.0 is out. npm shows the README of the release tag.
5. Land it on `develop` and wait for a green CI. Create `main` once, with `git push origin develop:main`. That
   push releases nothing, because there is no tag yet.
6. Actions → Release → Run workflow, on `main`, with `first_release` ticked. It releases 1.0.0. A publish job
   that fails can be run again: what is already published is skipped.
7. npm, for each of the six packages: Settings → Trusted publisher → GitHub Actions, `tinesoft/aioptim`,
   `release.yml`. Then delete the secret `NPM_TOKEN`. Replace the crates.io token by one with only
   `publish-update`.

Later releases: `pnpm release:promote`.

**To know:**

- `pnpm release:dry` failed before, as there is no tag to start from. It now previews what CI would do.
- The binary carries the licences of the crates in it, in `THIRD_PARTY_NOTICES.md`. CI fails when a new crate
  is not listed.
- The screenshots show version 0.1.0, the one they were drawn with.
- Tickets 06 (the retro with opencode), 07 and 09 to 24 still wait for a check on real sessions. They don't
  hold up 1.0.0: the README says what is not checked.
- On 2026-12-26 both secrets were set, Actions could create pull requests, the npm organization existed and
  `main` had been created: steps 1 to 3 are done. Step 6 is next, once `main` is at `develop`.
- On 2026-12-28, 1.0.0 was released to GitHub, crates.io and npm. Step 7 is now `pnpm release:trust`
  (`tools/scripts/trusted-publishing.mjs`), for crates.io as well as npm: no token is stored, so the
  `publish-update` token is not needed. It is written and tested against fakes, and not yet run for real. Left
  for the maintainer: run it once the new `release.yml` is on `develop` and before the next release, revoke the
  old tokens, then run it with `--lock` after that release.
