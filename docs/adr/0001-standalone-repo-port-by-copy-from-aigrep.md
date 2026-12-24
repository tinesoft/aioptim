# Standalone repo, code ported from aigrep by copy

aioptim lives in its own repo (`tinesoft/aioptim`) with the same tooling as aigrep: pnpm + Nx +
`@monodon/rust`, husky/commitlint/lint-staged, and ported `ci.yml`/`release.yml`. Where aigrep
already has something useful (store layouts, redaction, harness codes, theme tokens), aioptim
**copies and adapts** it. It does not depend on `aigrep-core`.

## Considered options

- **Depend on `aigrep-core` from crates.io.** Rejected: its session model keeps text and drops what
  every finding needs (tokens, errors, times, line ranges), and it pulls in candle for semantic
  search.
- **A shared adapters crate.** Rejected for now, for the reason aigrep gave in its own ADR 0001: the
  two products read different things from the same files, and their releases would be tied together.

## Consequences

A change to a harness's store format has to be made in both repos. The research notes in
`.scratch/aioptim/research/` are copies too: they speak of aigrep, and say where each format was
verified.
