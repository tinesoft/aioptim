#!/usr/bin/env node
// Promotes develop to main, which runs the release workflow: fast-forwards origin/main to
// origin/develop, but only when CI passed on that exact commit. Run from the workspace root:
//
//   pnpm release:promote            # check, then push
//   pnpm release:promote --dry-run  # check only
//
// Needs `gh` signed in. A red, running or missing CI run stops it before anything is pushed.

import { execFileSync } from 'node:child_process';

const DRY_RUN = process.argv.includes('--dry-run');

const run = (cmd, args) =>
    execFileSync(cmd, args, {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'inherit'],
    }).trim();
const stop = (why) => {
    console.error(`release:promote: ${why}`);
    process.exit(1);
};

run('git', ['fetch', '--quiet', 'origin', 'develop', 'main']);
const sha = run('git', ['rev-parse', 'origin/develop']);
const short = sha.slice(0, 7);

if (run('git', ['rev-parse', 'origin/main']) === sha) {
    stop(`main is already at develop (${short}): nothing to release.`);
}
try {
    run('git', ['merge-base', '--is-ancestor', 'origin/main', sha]);
} catch {
    stop(
        'main is not an ancestor of develop, so it cannot fast-forward. Rebase develop onto main first.',
    );
}

const runs = JSON.parse(
    run('gh', [
        'run',
        'list',
        '--workflow',
        'ci.yml',
        '--commit',
        sha,
        '--json',
        'status,conclusion,url',
        '--limit',
        '1',
    ]),
);
if (runs.length === 0) {
    stop(
        `no CI run for develop (${short}) yet: push develop and let CI finish first.`,
    );
}
const [ci] = runs;
if (ci.status !== 'completed') {
    stop(`CI on develop (${short}) is still ${ci.status}: ${ci.url}`);
}
if (ci.conclusion !== 'success') {
    stop(`CI on develop (${short}) ended in ${ci.conclusion}: ${ci.url}`);
}

if (DRY_RUN) {
    console.log(
        `CI passed on develop (${short}): would fast-forward main (dry run).`,
    );
    process.exit(0);
}
console.log(`CI passed on develop (${short}): fast-forwarding main.`);
execFileSync('git', ['push', 'origin', `${sha}:refs/heads/main`], {
    stdio: 'inherit',
});
