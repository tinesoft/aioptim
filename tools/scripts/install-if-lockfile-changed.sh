#!/bin/sh
# Runs `pnpm install --prefer-offline` when pnpm-lock.yaml differs between two commits, so a
# merge, checkout or rebase that changes the dependencies leaves node_modules in step with them
# (otherwise the pre-commit hook fails later, e.g. "vitest: not found").
# Usage: install-if-lockfile-changed.sh <old-commit> <new-commit>   (called by the husky hooks)
old=$1
new=$2
git rev-parse -q --verify "$old^{commit}" >/dev/null 2>&1 || exit 0
git rev-parse -q --verify "$new^{commit}" >/dev/null 2>&1 || exit 0
git diff --quiet "$old" "$new" -- pnpm-lock.yaml && exit 0
echo "pnpm-lock.yaml changed: running pnpm install --prefer-offline" >&2
pnpm install --prefer-offline
