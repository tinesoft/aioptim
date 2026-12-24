import { test } from 'node:test';
import assert from 'node:assert/strict';
import { DatabaseSync } from 'node:sqlite';
import { zstdCompressSync } from 'node:zlib';
import { HARNESSES, compare, readTalk, readTask } from './count-tokens.mjs';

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

const codex = (...records) =>
    HARNESSES.codex.read(
        records
            .map(([type, payload, ordinal]) =>
                JSON.stringify({ type, payload, ordinal }),
            )
            .join('\n'),
    );
const used = (input, cached, output) => ({
    input_tokens: input,
    cached_input_tokens: cached,
    output_tokens: output,
});
const tokenCount = (total, last) => [
    'event_msg',
    {
        type: 'token_count',
        info: { total_token_usage: total, last_token_usage: last },
    },
];
const turn = ['turn_context', { model: 'gpt-6.1-sol', turn_id: 't1' }];

test('codex: a repeated count is one response, and cached input is not fresh', () => {
    const first = tokenCount(used(10, 4, 1), used(10, 4, 1));
    const { responses, own } = codex(
        turn,
        first,
        first,
        tokenCount(used(30, 20, 3), used(20, 16, 2)),
    );
    const n = { input: 10, output: 3, cache_read: 20, cache_write: 0 };
    assert.deepEqual(own, new Map([['gpt-6.1-sol', n]]));
    const { counted } = compare([{ session: 's', responses, own }]);
    assert.equal(counted.size, 0, 'not scanned');
    const inputs = [...responses.values()].map((r) => r.input);
    assert.deepEqual(inputs, [6, 4]);
});

test('codex: a usage record replaces the counts, and inherited ones are skipped', () => {
    const record = (id, ordinal) => [
        'token_usage_record',
        { response_id: id, model: 'gpt-6.2-sol', usage: used(10, 4, 1) },
        ordinal,
    ];
    const { responses } = codex(
        ['session_meta', { subagent_history_start_ordinal: 3 }, 0],
        [...turn, 1],
        record('parent', 2),
        record('own', 3),
        [...tokenCount(used(10, 4, 1), used(10, 4, 1)), 4],
    );
    assert.deepEqual([...responses.keys()], ['own']);
    assert.equal(responses.get('own').model, 'gpt-6.2-sol');
});

test('opencode: a session in both generations of tables counts once', () => {
    const db = new DatabaseSync(':memory:');
    const tokens = {
        input: 1,
        output: 2,
        reasoning: 3,
        cache: { read: 4, write: 5 },
    };
    const v1 = JSON.stringify({
        role: 'assistant',
        modelID: 'claude-opus-5-6',
        time: { created: 7 },
        tokens,
    });
    const v2 = JSON.stringify({ model: { id: 'claude-opus-5-6' }, tokens });
    db.exec(`
        CREATE TABLE session (id, tokens_input, tokens_output, tokens_reasoning,
            tokens_cache_read, tokens_cache_write);
        CREATE TABLE message (session_id, data);
        CREATE TABLE session_v2 (id);
        CREATE TABLE session_message (session_id, type, time_created, data);
        INSERT INTO session VALUES ('a', 9, 9, 9, 9, 9), ('b', 1, 2, 3, 4, 5);
        INSERT INTO message VALUES ('a', '${v1}'), ('b', '${v1}');
        INSERT INTO session_v2 VALUES ('a');
        INSERT INTO session_message VALUES ('a', 'assistant', 7, '${v2}'),
            ('a', 'compaction', 8, '${v2}'), ('a', 'user', 9, '{}');
    `);
    const [a, b] = HARNESSES.opencode.database(db);
    assert.deepEqual([a.id, a.responses.size, a.own], ['a', 2, null]);
    const n = { input: 1, output: 5, cache_read: 4, cache_write: 5 };
    assert.deepEqual(
        [...b.responses.values()],
        [{ model: 'claude-opus-5-6', calls: 1, ...n }],
    );
    assert.deepEqual(b.own, new Map([['claude-opus-5-6', n]]));
    db.close();
});

test('a task: a request takes the model of its answer, and a sum is no call', () => {
    const say = (ts, name, info) => ({
        ts,
        say: name,
        text: JSON.stringify(info),
    });
    const log = JSON.stringify([
        say(1, 'text', {}),
        say(2, 'api_req_started', {
            tokensIn: 16,
            tokensOut: 2,
            cacheReads: 10,
            cacheWrites: 5,
        }),
        say(4, 'api_req_started', { cancelReason: 'user_cancelled' }),
        say(5, 'subagent_usage', { tokensIn: 100, tokensOut: 3 }),
    ]);
    const history = [
        { role: 'user', content: '<model>glm-5</model>', ts: 2 },
        { role: 'assistant', content: 'ok', ts: 3 },
    ];
    const tokens = (cacheInInput) =>
        [...readTask(log, history, cacheInInput).responses.values()].map(
            ({ model, calls, input }) => [model, calls, input],
        );
    assert.deepEqual(tokens(true), [
        ['glm-5', 1, 1],
        ['glm-5', 0, 100],
    ]);
    assert.deepEqual(tokens(false), [
        ['glm-5', 1, 16],
        ['glm-5', 0, 100],
    ]);
});

test('cline: cached input is not fresh, and what a compaction removed is counted', () => {
    const usage = (input) => ({
        inputTokens: input,
        outputTokens: 1,
        cacheReadTokens: 10,
        cacheWriteTokens: 5,
    });
    const text = JSON.stringify({
        messages: [
            {
                role: 'user',
                ts: 1,
                metadata: { kind: 'compaction', usageBefore: usage(115) },
            },
            {
                role: 'assistant',
                ts: 2,
                metrics: usage(16),
                modelInfo: { id: 'glm-5' },
            },
            { role: 'assistant', ts: 3 },
        ],
    });
    const all = [...readTalk(text, 'kimi-k3').responses.values()];
    assert.deepEqual(
        all.map(({ model, calls, input }) => [model, calls, input]),
        [
            ['kimi-k3', 0, 100],
            ['glm-5', 1, 1],
        ],
    );
});

test('goose: each call is in the ledger, and an older session has a sum', () => {
    const db = new DatabaseSync(':memory:');
    db.exec(`
        CREATE TABLE sessions (id, session_type, model_config_json, accumulated_input_tokens,
            accumulated_output_tokens, accumulated_cache_read_tokens, accumulated_cache_write_tokens);
        CREATE TABLE usage_ledger (id, session_id, model, input_tokens, output_tokens,
            cache_read_tokens, cache_write_tokens, cost_source);
        INSERT INTO sessions VALUES ('a', 'user', '{"model_name":"glm-5"}', 36, 4, 20, 10),
            ('old', 'user', '{"model_name":"glm-5"}', 16, 2, 10, 5), ('x', 'hidden', NULL, 9, 9, 9, 9);
        INSERT INTO usage_ledger VALUES (1, 'a', NULL, 20, 2, 10, 5, 'carried_forward'),
            (2, 'a', 'glm-5', 16, 2, 10, 5, 'provider');
    `);
    const [a, old, ...rest] = HARNESSES.goose.database(db);
    assert.deepEqual(rest, []);
    const inputs = (s) =>
        [...s.responses.values()].map((r) => [r.model, r.calls, r.input]);
    assert.deepEqual(inputs(a), [
        ['glm-5', 0, 5],
        ['glm-5', 1, 1],
    ]);
    assert.deepEqual(a.own.get('glm-5'), {
        input: 6,
        output: 4,
        cache_read: 20,
        cache_write: 10,
    });
    assert.deepEqual(inputs(old), [['glm-5', 0, 1]]);
    db.close();
});

test('zed: a thread has one sum, compressed or not', () => {
    const db = new DatabaseSync(':memory:');
    const thread = JSON.stringify({
        model: { provider: 'anthropic', model: 'claude-opus-5-6' },
        cumulative_token_usage: {
            input_tokens: 1,
            output_tokens: 2,
            cache_read_input_tokens: 10,
        },
    });
    db.exec('CREATE TABLE threads (id, data_type, data)');
    const insert = db.prepare('INSERT INTO threads VALUES (?, ?, ?)');
    insert.run('a', 'zstd', zstdCompressSync(thread));
    insert.run('b', 'json', Buffer.from(thread));
    const sum = {
        model: 'claude-opus-5-6',
        calls: 0,
        input: 1,
        output: 2,
        cache_read: 10,
        cache_write: 0,
    };
    for (const { responses } of HARNESSES.zed.database(db))
        assert.deepEqual([...responses.values()], [sum]);
    db.close();
});

test('qwen: cached input is not fresh, and a compaction is no call', () => {
    const records = [
        {
            uuid: 'a',
            type: 'assistant',
            model: 'qwen4-coder-plus',
            usageMetadata: {
                promptTokenCount: 10,
                cachedContentTokenCount: 4,
                candidatesTokenCount: 1,
                thoughtsTokenCount: 2,
                totalTokenCount: 13,
            },
        },
        ...['x########0', 'compress-1'].map((prompt_id) => ({
            uuid: prompt_id,
            type: 'system',
            systemPayload: {
                uiEvent: {
                    'event.name': 'qwen-code.api_response',
                    model: 'qwen4-coder-plus',
                    prompt_id,
                    input_token_count: 5,
                    total_token_count: 6,
                },
            },
        })),
    ];
    const { responses } = HARNESSES.qwen.read(
        records.map((r) => JSON.stringify(r)).join('\n'),
    );
    const model = 'qwen4-coder-plus';
    assert.deepEqual(
        [...responses.values()],
        [
            {
                model,
                calls: 1,
                input: 6,
                output: 3,
                cache_read: 4,
                cache_write: 0,
            },
            {
                model,
                calls: 0,
                input: 5,
                output: 1,
                cache_read: 0,
                cache_write: 0,
            },
        ],
    );
});

test('droid: the settings hold one sum, which covers no known number of calls', () => {
    const { responses } = HARNESSES.droid.read(
        '',
        '',
        JSON.stringify({
            model: 'glm-5.3',
            tokenUsage: {
                inputTokens: 1,
                outputTokens: 2,
                cacheReadTokens: 3,
                cacheCreationTokens: 4,
                thinkingTokens: 5,
            },
        }),
    );
    assert.deepEqual(
        [...responses.values()],
        [
            {
                model: 'glm-5.3',
                calls: 0,
                input: 1,
                output: 2,
                cache_read: 3,
                cache_write: 4,
            },
        ],
    );
});

test('continue: the sum counts for what no message has', () => {
    const { responses } = HARNESSES.continue.read(
        JSON.stringify({
            sessionId: 's',
            history: [
                { message: { role: 'user', content: 'x' } },
                {
                    message: {
                        role: 'assistant',
                        content: 'y',
                        usage: {
                            promptTokens: 10,
                            completionTokens: 1,
                            promptTokensDetails: { cachedTokens: 5 },
                        },
                    },
                },
            ],
            usage: {
                promptTokens: 30,
                completionTokens: 3,
                promptTokensDetails: { cachedTokens: 5, cacheWriteTokens: 0 },
            },
        }),
    );
    const numbers = { model: '', cache_write: 0 };
    assert.deepEqual(
        [...responses.values()],
        [
            { ...numbers, calls: 1, input: 10, output: 1, cache_read: 5 },
            { ...numbers, calls: 0, input: 20, output: 2, cache_read: 0 },
        ],
    );
});

test('vibe: both versions keep one sum, with the cached tokens in the input', () => {
    const session_id = 's';
    const config = { active_model: 'devstral' };
    for (const sum of [
        {
            token_usage: {
                input_tokens: 10,
                cached_input_tokens: 4,
                output_tokens: 2,
            },
        },
        {
            stats: {
                session_prompt_tokens: 10,
                session_cached_tokens: 4,
                session_completion_tokens: 2,
            },
        },
    ]) {
        const { responses } = HARNESSES.vibe.read(
            '',
            '',
            JSON.stringify({ session_id, config, ...sum }),
        );
        assert.deepEqual(
            [...responses.values()],
            [
                {
                    model: 'devstral',
                    calls: 0,
                    input: 6,
                    output: 2,
                    cache_read: 4,
                    cache_write: 0,
                },
            ],
        );
    }
});

test('cursor: a bubble with tokens is a call, and `default` names no model', () => {
    const db = new DatabaseSync(':memory:');
    db.exec('CREATE TABLE cursorDiskKV (key, value)');
    const insert = db.prepare('INSERT INTO cursorDiskKV VALUES (?, ?)');
    const put = (key, value) => insert.run(key, JSON.stringify(value));
    const list = ['1', '2', '3', '4'].map((bubbleId) => ({ bubbleId }));
    const modelConfig = { modelName: 'default' };
    put('composerData:a', { modelConfig, fullConversationHeadersOnly: list });
    put('composerData:b', { modelConfig, fullConversationHeadersOnly: [] });
    put('composerConvHeaders:b:000000', list);
    for (const id of ['a', 'b']) {
        const tokenCount = { inputTokens: 3, outputTokens: 4 };
        put(`bubbleId:${id}:1`, { type: 2, tokenCount });
        put(`bubbleId:${id}:2`, {
            type: 1,
            tokenCount,
            modelInfo: { modelName: 'grok-4.7' },
        });
        put(`bubbleId:${id}:3`, { type: 2, tokenCount });
        const none = { inputTokens: 0, outputTokens: 0 };
        put(`bubbleId:${id}:4`, { type: 2, tokenCount: none });
    }
    const chats = HARNESSES.cursor.database(db);
    assert.deepEqual(
        chats.map(({ id, responses }) => [
            id,
            [...responses.values()].map((r) => [r.model, r.input, r.output]),
        ]),
        ['a', 'b'].map((id) => [
            id,
            [
                ['', 3, 4],
                ['grok-4.7', 3, 4],
            ],
        ]),
    );
    db.close();
});

test('copilot-vscode: changes are replayed, and a request has its sum', () => {
    const rounds = [{ id: 'a' }, { id: 'b' }];
    const model = 'claude-opus-5.6';
    const lines = [
        { kind: 0, v: { requests: [{ requestId: 'gone' }] } },
        {
            kind: 2,
            k: ['requests'],
            i: 0,
            v: [
                {
                    requestId: '1',
                    modelId: `copilot/${model}`,
                    result: { metadata: { toolCallRounds: rounds } },
                    promptTokens: 7,
                    completionTokens: 2,
                },
            ],
        },
        {
            kind: 1,
            k: ['requests', 0, 'modelTotals'],
            v: [{ model, inputTokens: 10, cachedTokens: 4, outputTokens: 2 }],
        },
    ];
    const { responses } = HARNESSES['copilot-vscode'].read(
        lines.map((l) => JSON.stringify(l)).join('\n'),
    );
    const none = { input: 0, output: 0, cache_read: 0, cache_write: 0 };
    const call = { model: 'claude-opus-5-6', calls: 1, ...none };
    assert.deepEqual(
        [...responses.values()],
        [call, call, { ...call, calls: 0, input: 6, output: 2, cache_read: 4 }],
    );
});

test('copilot-cli: records count each call, and before them the sums at the end', () => {
    const usage = (inputTokens, cacheReadTokens, outputTokens) => ({
        inputTokens,
        cacheReadTokens,
        cacheWriteTokens: 0,
        outputTokens,
    });
    const model = 'gpt-5.6';
    const end = (sum) => ({
        type: 'session.shutdown',
        data: { modelMetrics: { [model]: { usage: sum } } },
    });
    const say = (apiCallId) => ({
        type: 'assistant.message',
        data: { apiCallId, model },
    });
    const events = [
        say('a'),
        say('a'),
        end(usage(10, 4, 1)),
        end(usage(30, 14, 3)),
        {
            type: 'session.usage_record',
            data: { usage: { model, apiCallId: 'b', ...usage(7, 2, 5) } },
        },
        say('b'),
        end(usage(37, 16, 8)),
    ];
    const { responses } = HARNESSES['copilot-cli'].read(
        events.map((e) => JSON.stringify(e)).join('\n'),
        'events.jsonl',
    );
    const row = (calls, input, output, cache_read) => ({
        model,
        calls,
        input,
        output,
        cache_read,
        cache_write: 0,
    });
    assert.deepEqual(
        [...responses.values()],
        [row(1, 0, 0, 0), row(0, 6, 1, 4), row(0, 10, 2, 10), row(1, 5, 5, 2)],
    );
});

test('antigravity: an answer, its failed attempt and a summary each have tokens', () => {
    // Every number here is below 128, which is one byte.
    const num = (field, n) => Buffer.from([field << 3, n]);
    const part = (field, ...data) => {
        const all = Buffer.concat(data.map((d) => Buffer.from(d)));
        const tag = (field << 3) | 2;
        const head = tag < 128 ? [tag] : [(tag & 127) | 128, tag >> 7];
        return Buffer.from([...head, all.length, ...all]);
    };
    const usage = (input, output, cached) =>
        Buffer.concat([num(2, input), num(3, output), num(5, cached)]);
    const failed = part(17, part(2, usage(7, 0, 0)), num(5, 1));
    const chat = part(
        1,
        part(4, usage(10, 2, 30), part(11, 'r1')),
        part(19, 'gemini-pro-default'),
        part(21, 'Gemini 3.1 Pro (High)'),
        failed,
    );
    const db = new DatabaseSync(':memory:');
    db.exec(`CREATE TABLE gen_metadata (idx, data);
             CREATE TABLE steps (idx, step_type, metadata)`);
    const answer = Buffer.concat([chat, part(2, [1])]);
    const insert = db.prepare('INSERT INTO gen_metadata VALUES (?, ?)');
    insert.run(0, answer);
    // The same response again.
    insert.run(1, answer);
    db.prepare('INSERT INTO steps VALUES (4, 23, ?)').run(
        part(9, usage(5, 1, 0)),
    );
    const [{ responses }] = HARNESSES.antigravity.database(db, 'a.db');
    assert.deepEqual(
        [...responses.values()].map((r) => [
            r.model,
            r.calls,
            r.input,
            r.output,
            r.cache_read,
        ]),
        [
            ['gemini-3.1-pro', 1, 10, 2, 30],
            ['gemini-3.1-pro', 0, 7, 0, 0],
            ['gemini-3.1-pro', 0, 5, 1, 0],
        ],
    );
});

test('grok: each turn has its sum, and a fork leaves out the ones it copied', () => {
    const turn = (at, name) =>
        JSON.stringify({
            params: {
                update: {
                    sessionUpdate: 'turn_completed',
                    prompt_id: 'p',
                    usage: {
                        modelUsage: {
                            [name]: {
                                inputTokens: 10,
                                cachedReadTokens: 4,
                                cacheCreationTokens: 1,
                                outputTokens: 2,
                                reasoningTokens: 1,
                            },
                        },
                    },
                },
                _meta: { agentTimestampMs: at },
            },
        });
    const text = [turn(1000, 'grok-4.6'), turn(9000, 'grok-4.7-build')].join(
        '\n',
    );
    const read = (about) => [
        ...HARNESSES.grok.read(text, '', JSON.stringify(about)).responses,
    ];
    assert.equal(read({}).length, 2);
    assert.equal(read({ session_kind: 'subagent' }).length, 0);
    assert.deepEqual(
        read({ forked_at: '1970-01-01T00:00:05Z' }).map(([, r]) => r),
        [
            {
                model: 'grok-4.7',
                calls: 0,
                input: 5,
                output: 2,
                cache_read: 4,
                cache_write: 1,
            },
        ],
    );
});

test('aider: each message has a rounded count, with the cached tokens in it or not', () => {
    const { responses } = HARNESSES.aider.read(
        [
            '# aider chat started at 2026-12-10 12:00:00',
            '> Main model: sonnet with diff edit format  ',
            '> Tokens: 11k sent, 2.0k cache write, 5.0k cache hit, 1.5k received.',
            '> Model: haiku⚡ with whole edit format  ',
            '> Tokens: 500 sent, 1,290 cached, 72 received. Cost: $0.01 message.  ',
        ].join('\n'),
    );
    const numbers = [...responses.values()].map((r) => [
        r.model,
        r.input,
        r.output,
        r.cache_read,
        r.cache_write,
    ]);
    assert.deepEqual(numbers, [
        ['sonnet', 4000, 1500, 5000, 2000],
        ['haiku', 500, 72, 1290, 0],
    ]);
});

test('devin: a retry counts once, and only the main chain has calls', () => {
    const db = new DatabaseSync(':memory:');
    db.exec(`CREATE TABLE sessions (id, model, main_chain_id, hidden);
        CREATE TABLE message_nodes (session_id, node_id, parent_node_id, chat_message);
        INSERT INTO sessions VALUES ('a', 'swe-2', 3, 0), ('h', 'swe-2', 1, 1)`);
    const add = (id, parent, request, model) =>
        db.prepare("INSERT INTO message_nodes VALUES ('a', ?, ?, ?)").run(
            id,
            parent,
            JSON.stringify({
                role: 'assistant',
                metadata: {
                    request_id: request,
                    generation_model: model,
                    metrics: {
                        input_tokens: 1,
                        output_tokens: 2,
                        cache_read_tokens: 10,
                        cache_creation_tokens: null,
                    },
                },
            }),
        );
    add(1, null, 'r1', 'gpt-5-5-high');
    add(2, null, 'r1', 'gpt-5-5-high');
    add(3, 1, 'r2', 'MODEL_PRIVATE_1');
    add(4, 1, 'r3', 'compactor');
    const used = { input: 1, output: 2, cache_read: 10, cache_write: 0 };
    const sessions = HARNESSES.devin.database(db);
    assert.equal(sessions.length, 1);
    assert.deepEqual(
        [...sessions[0].responses.values()],
        [
            { model: 'gpt-5.5', calls: 1, ...used },
            { model: 'swe-2', calls: 1, ...used },
            { model: 'compactor', calls: 0, ...used },
        ],
    );
    db.close();
});
