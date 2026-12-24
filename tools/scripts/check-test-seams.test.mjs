import { test } from 'node:test';
import assert from 'node:assert/strict';
import { check } from './check-test-seams.mjs';

const legacy = new Map([['crates/a/src/old.rs', 2]]);
const testMod = (n) =>
    `#[cfg(test)]\nmod tests {\n${'    #[test]\n    fn t() {}\n'.repeat(n)}}\n`;

test('a tree matching LEGACY passes', () => {
    const sources = new Map([
        ['crates/a/src/old.rs', testMod(2)],
        ['crates/a/src/new.rs', 'pub fn f() {}\n'],
    ]);
    assert.deepEqual(check(sources, legacy), []);
});

test('a #[cfg(test)] module in a file off LEGACY fails', () => {
    const sources = new Map([
        ['crates/a/src/old.rs', testMod(2)],
        ['crates/a/src/new.rs', testMod(1)],
    ]);
    assert.match(
        check(sources, legacy).join('\n'),
        /crates\/a\/src\/new\.rs: tests go through a seam/,
    );
});

test('a new #[test] in a LEGACY file fails', () => {
    const sources = new Map([['crates/a/src/old.rs', testMod(3)]]);
    assert.match(
        check(sources, legacy).join('\n'),
        /holds 3 #\[test\]s, LEGACY allows 2/,
    );
});

test('a test moved out of a LEGACY file asks for a lower count', () => {
    const sources = new Map([['crates/a/src/old.rs', testMod(1)]]);
    assert.match(
        check(sources, legacy).join('\n'),
        /lower its LEGACY count from 2 to 1/,
    );
});

test('a LEGACY file with no test left comes off the list', () => {
    const sources = new Map([['crates/a/src/old.rs', 'pub fn f() {}\n']]);
    assert.match(
        check(sources, legacy).join('\n'),
        /holds no #\[test\] any more/,
    );
});
