import { test } from 'node:test';
import assert from 'node:assert/strict';
import { HARNESSES, compare } from './count-tokens.mjs';

const response = (id, output, model = 'claude-opus-5-6') =>
    JSON.stringify({
        type: 'assistant',
        message: {
            id,
            model,
            usage: {
                input_tokens: 1,
                output_tokens: output,
                cache_read_input_tokens: 10,
                cache_creation_input_tokens: 5,
            },
        },
    });
const { read, session } = HARNESSES['claude-code'];
const file = (name, lines, stored = null) => ({
    session: name,
    ...read(lines.join('\n')),
    stored,
});
const numbers = (calls, output) =>
    new Map([
        [
            'claude-opus-5-6',
            {
                calls,
                input: calls,
                output,
                cache_read: 10 * calls,
                cache_write: 5 * calls,
            },
        ],
    ]);

test('a response on several lines counts once, with its final output', () => {
    const lines = [response('a', 2), response('a', 9), response('b', 1)];
    const result = compare([file('s1', lines, numbers(2, 10))]);
    assert.deepEqual(result.counted, numbers(2, 10));
    assert.deepEqual(result.differ, []);
});

test('messages the harness wrote itself and broken lines do not count', () => {
    const lines = [response('a', 1), response('x', 7, '<synthetic>'), '{"type'];
    assert.deepEqual(
        compare([file('s1', lines, numbers(1, 1))]).counted,
        numbers(1, 1),
    );
});

test('a session aioptim counts differently is reported', () => {
    const result = compare([file('s1', [response('a', 3)], numbers(1, 2))]);
    assert.deepEqual(result.differ, ['s1']);
});

test('both sides of a fork are left out', () => {
    const result = compare([
        file('s1', [response('a', 1)], numbers(1, 1)),
        file('fork', [response('a', 1), response('b', 1)], numbers(1, 1)),
        file('s2', [response('c', 4)], numbers(1, 4)),
    ]);
    assert.equal(result.copied, 2);
    assert.deepEqual(result.counted, numbers(1, 4));
    assert.deepEqual(result.differ, []);
});

test('a file changed since the scan is not a difference', () => {
    const result = compare([file('s1', [response('a', 1)])]);
    assert.equal(result.changed, 1);
    assert.deepEqual(result.differ, []);
});

test("a subagent counts towards its parent's own totals", () => {
    const own = JSON.stringify({
        type: 'cost-state',
        modelUsage: { 'claude-opus-5-6': { inputTokens: 2, outputTokens: 5 } },
    });
    assert.equal(session('/p/s1/subagents/agent-x.jsonl'), 's1');
    const result = compare([
        file('s1', [response('a', 2), own]),
        file('s1', [response('b', 3)]),
    ]);
    assert.equal(result.countedWithOwn.get('claude-opus-5-6').output, 5);
    assert.equal(result.own.get('claude-opus-5-6').output, 5);
});
