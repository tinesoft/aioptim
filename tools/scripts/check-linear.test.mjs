import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT = fileURLToPath(new URL('./check-linear.mjs', import.meta.url));
const GONE = '1'.repeat(40);
const NONE = '0'.repeat(40);

// Git sets these in a hook, and they would point the test at this repository.
const env = Object.fromEntries(
    Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_')),
);

/** A repository with two commits, or with a merge commit on top of them. */
function repo(t, { merge }) {
    const cwd = mkdtempSync(path.join(tmpdir(), 'check-linear-'));
    t.after(() => rmSync(cwd, { recursive: true, force: true }));
    const git = (...args) =>
        execFileSync(
            'git',
            [
                ...[
                    '-c',
                    'user.name=Test',
                    '-c',
                    'user.email=test@example.com',
                ],
                ...['-c', 'commit.gpgsign=false', ...args],
            ],
            { cwd, env, encoding: 'utf8' },
        ).trim();
    const commit = (name) => git('commit', '--allow-empty', '-qm', name);
    git('init', '-q', '-b', 'develop');
    commit('one');
    const first = git('rev-parse', 'HEAD');
    if (merge) {
        git('checkout', '-qb', 'side');
        commit('side');
        git('checkout', '-q', 'develop');
    }
    commit('two');
    if (merge) git('merge', '-q', '--no-ff', '-m', 'merge', 'side');
    const head = git('rev-parse', 'HEAD');
    const check = (base) =>
        spawnSync('node', [SCRIPT, `${base}..${head}`], {
            cwd,
            env,
            encoding: 'utf8',
        });
    return { first, check };
}

test('a linear history passes, also after a first push or a force push', (t) => {
    const { first, check } = repo(t, { merge: false });
    for (const base of [first, NONE, GONE]) {
        const { status, stderr } = check(base);
        assert.equal(status, 0, stderr);
    }
});

test('a merge commit fails, also after a first push or a force push', (t) => {
    const { first, check } = repo(t, { merge: true });
    for (const base of [first, NONE, GONE]) {
        const { status, stderr } = check(base);
        assert.equal(status, 1);
        assert.match(stderr, /Merge commits are not allowed/);
    }
});
