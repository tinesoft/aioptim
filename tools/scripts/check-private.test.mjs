import { test } from 'node:test';
import assert from 'node:assert/strict';
import { check } from './check-private.mjs';

// Private-looking values are put together here, so that this file passes the check itself.
const home = (name) => ['', 'home', name, 'code'].join('/');
const one = (text) => check(new Map([['notes.md', text]]));

test('placeholders and made-up values pass', () => {
    assert.deepEqual(
        one(
            `${home('user')} ${home('node')} projects/-tmp-demo AKIAIOSFODNN7EXAMPLE`,
        ),
        [],
    );
});

test('a home folder fails, on every system', () => {
    for (const path of [
        home('somebody'),
        ['', 'Users', 'somebody', 'code'].join('/'),
        ['C:', 'Users', 'somebody'].join('\\'),
        ['C:', 'Users', 'somebody'].join('\\\\'),
    ]) {
        assert.match(one(`a\n${path}`).join(), /^notes\.md:2: .*home folder/);
    }
});

test('a Claude Code project folder fails', () => {
    assert.match(
        one(['projects', '-workspaces-secret'].join('/')).join(),
        /project folder/,
    );
});

test('a secret fails, and is not printed', () => {
    const body = 'aB3'.repeat(12);
    for (const key of ['sk-ant-api03-', 'ghp_', 'npm_'].map((p) => p + body)) {
        const problems = one(`key ${key}`).join();
        assert.match(problems, /looks like a secret/);
        assert.ok(!problems.includes(body));
    }
    const pem = `-----BEGIN ${'PRIVATE'} KEY-----\n${'A'.repeat(64)}\n`;
    assert.match(one(pem).join(), /a private key/);
});

test('a transcript fails, whatever it holds', () => {
    const files = new Map([['crates/a/tests/session.jsonl', '{}']]);
    assert.match(check(files).join(), /looks like a session transcript/);
});
