// Counts the tokens in a harness's own store, without aioptim's adapter, and compares them with
// what aioptim stored. It only reads, and prints totals and session ids, never text. The totals are
// private: put ratios in a ticket, not these numbers.
//
//   export AIOPTIM_HOME=$(mktemp -d)
//   pnpm nx run aioptim:run
//   node tools/scripts/count-tokens.mjs claude-code     (or codex, opencode, kilo-code, cline, goose, zed, qwen, droid, continue, vibe, cursor, copilot-vscode, copilot-cli, antigravity, grok, aider, devin)
//
// Sessions that share a response, as a fork or a resumed session does, are left out: aioptim counts
// the copy once, and the harness's own totals can cover both. So are files that changed since the scan.
// Exits with 1 when a session differs from aioptim's numbers.
import { createHash } from 'node:crypto';
import {
    copyFileSync,
    existsSync,
    mkdtempSync,
    readFileSync,
    readdirSync,
    rmSync,
    statSync,
} from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { fileURLToPath } from 'node:url';
import { zstdDecompressSync } from 'node:zlib';

const FIELDS = ['calls', 'input', 'output', 'cache_read', 'cache_write'];

/** The `User` folders of these editors. */
const editorUsers = (editors) =>
    [
        process.env.XDG_CONFIG_HOME ?? path.join(homedir(), '.config'),
        path.join(homedir(), 'Library', 'Application Support'),
        process.env.APPDATA ?? path.join(homedir(), 'AppData', 'Roaming'),
    ].flatMap((dir) => editors.map((e) => path.join(dir, e, 'User')));

/** Where VS Code and the editors made from it keep the data of the extension `id`. */
function extensions(id) {
    const editors = [
        'Code',
        'Code - Insiders',
        'VSCodium',
        'Cursor',
        'Windsurf',
        'Antigravity',
    ];
    const servers = [
        '.vscode-server',
        '.vscode-server-insiders',
        '.vscodium-server',
        '.cursor-server',
        '.windsurf-server',
    ];
    return [
        ...editorUsers(editors),
        ...servers.map((s) => path.join(homedir(), s, 'data', 'User')),
    ].map((dir) => path.join(dir, 'globalStorage', id));
}

/** The task folders of Cline, and of the extensions made from it, in the folders `roots`. */
const taskFiles = (roots) =>
    roots
        .map((root) => path.join(root, 'tasks'))
        .filter((dir) => existsSync(dir))
        .flatMap((dir) =>
            readdirSync(dir).map((id) =>
                path.join(dir, id, 'ui_messages.json'),
            ),
        )
        .filter((file) => existsSync(file));

/** The tokens in a task's `ui_messages.json`, with the models from the `history` next to it. */
export function readTask(text, history, cacheInInput) {
    const responses = new Map();
    let used = '';
    const models = [];
    for (const message of history) {
        used =
            message.modelInfo?.modelId ??
            JSON.stringify(message.content)
                .match(/<model>(.+?)<\/model>/)?.[1]
                .trim() ??
            used;
        if (message.role === 'assistant')
            models.push({ ts: message.ts ?? 0, model: used });
    }
    for (const [n, { ts, say, text: info }] of JSON.parse(text).entries()) {
        const one = say === 'api_req_started';
        if (!one && !['deleted_api_reqs', 'subagent_usage'].includes(say))
            continue;
        const u = JSON.parse(info || '{}');
        const cache_read = u.cacheReads ?? 0;
        const cache_write = u.cacheWrites ?? 0;
        const cached = cacheInInput ? cache_read + cache_write : 0;
        const input = u.tokensIn ?? 0;
        const tokens = {
            input: input < cached ? input : input - cached,
            output: u.tokensOut ?? 0,
            cache_read,
            cache_write,
        };
        if (!Object.values(tokens).some((v) => v > 0)) continue;
        // A request belongs to the answer after it, a sum to the answer before it.
        const answer = one
            ? models.find((m) => m.ts >= ts)
            : models.findLast((m) => m.ts <= ts);
        const id = one ? `${ts} ${JSON.stringify(tokens)}` : `${ts} ${n}`;
        responses.set(id, {
            model: (answer ?? models.at(-1))?.model ?? '',
            calls: one ? 1 : 0,
            ...tokens,
        });
    }
    return { responses, own: null };
}

const taskHistory = (file) =>
    JSON.parse(
        readFileSync(
            path.join(path.dirname(file), 'api_conversation_history.json'),
            'utf8',
        ),
    );

/** What Cline says about the session of a messages file. */
const manifest = (file) => {
    const dir = path.dirname(file);
    const about = path.join(dir, `${path.basename(dir)}.json`);
    return existsSync(about) ? JSON.parse(readFileSync(about, 'utf8')) : {};
};

/** The tokens in a session of Cline's CLI, where `model` is the one it started with. */
export function readTalk(text, model = '') {
    const responses = new Map();
    const add = (id, calls, u) => {
        const cache_read = u?.cacheReadTokens ?? 0;
        const cache_write = u?.cacheWriteTokens ?? 0;
        const tokens = {
            // It counts the cached tokens in the input.
            input: Math.max(
                (u?.inputTokens ?? 0) - cache_read - cache_write,
                0,
            ),
            output: u?.outputTokens ?? 0,
            cache_read,
            cache_write,
        };
        if (Object.values(tokens).some((v) => v > 0))
            responses.set(`${id} ${JSON.stringify(tokens)}`, {
                model,
                calls,
                ...tokens,
            });
    };
    for (const { role, ts, metadata, metrics, modelInfo } of JSON.parse(text)
        .messages) {
        // What a compaction removed, as one sum.
        if (metadata?.kind === 'compaction')
            add(`sum ${ts}`, 0, metadata.usageBefore);
        if (role !== 'assistant') continue;
        model = modelInfo?.id ?? model;
        add(ts, 1, metrics);
    }
    return { responses, own: null };
}

/** opencode's store, or that of a harness built from its code. */
const opencodeStore = (folder, variable, names) => ({
    files() {
        const root = path.join(
            process.env.XDG_DATA_HOME ??
                path.join(homedir(), '.local', 'share'),
            folder,
        );
        const named = process.env[variable];
        const found = existsSync(root)
            ? readdirSync(root)
                  .filter((f) => names.test(f))
                  .map((f) => path.join(root, f))
            : [];
        if (named && named !== ':memory:')
            found.push(path.resolve(root, named));
        return [...new Set(found)].filter((f) => existsSync(f));
    },
    database(db) {
        const columns = (table) =>
            db.prepare(`SELECT name FROM pragma_table_info(?)`).all(table);
        const sessions = new Map();
        const generation = (table, messages) => {
            if (!columns(table).length) return;
            const totals = columns(table).some(
                (c) => c.name === 'tokens_input',
            );
            const known = new Set(sessions.keys());
            for (const row of db.prepare(`SELECT * FROM ${table}`).all()) {
                if (known.has(row.id)) continue;
                sessions.set(row.id, {
                    id: row.id,
                    session: row.id,
                    responses: new Map(),
                    own: null,
                    totals: totals && {
                        input: row.tokens_input,
                        output: row.tokens_output + row.tokens_reasoning,
                        cache_read: row.tokens_cache_read,
                        cache_write: row.tokens_cache_write,
                    },
                });
            }
            for (const row of db.prepare(messages).all()) {
                const tokens = JSON.parse(row.tokens ?? 'null');
                if (!tokens || known.has(row.session_id)) continue;
                const n = {
                    input: tokens.input,
                    output: tokens.output + (tokens.reasoning ?? 0),
                    cache_read: tokens.cache?.read ?? 0,
                    cache_write: tokens.cache?.write ?? 0,
                };
                if (!Object.values(n).some((v) => v > 0)) continue;
                // A fork copies a message under a new id, with its time and tokens.
                const id = `${row.created} ${JSON.stringify(n)}`;
                sessions.get(row.session_id)?.responses.set(id, {
                    model: row.model,
                    calls: 1,
                    ...n,
                });
            }
        };
        generation(
            'session_v2',
            `SELECT session_id, time_created AS created,
                    json_extract(data, '$.model.id') AS model,
                    json_extract(data, '$.tokens') AS tokens
                 FROM session_message WHERE type IN ('assistant', 'compaction')`,
        );
        generation(
            'session',
            `SELECT session_id, json_extract(data, '$.time.created') AS created,
                    json_extract(data, '$.modelID') AS model,
                    json_extract(data, '$.tokens') AS tokens
                 FROM message WHERE json_extract(data, '$.role') = 'assistant'`,
        );
        return [...sessions.values()].map(({ totals, ...session }) => {
            // opencode keeps one total for all models.
            const models = new Set(
                [...session.responses.values()].map((r) => r.model),
            );
            if (totals && models.size === 1)
                session.own = new Map([[[...models][0], totals]]);
            return session;
        });
    },
});

const kiloDatabase = opencodeStore(
    'kilo',
    'KILO_DB',
    /^(kilo|opencode).*\.db$/,
);

/**
 * One entry per harness. `files` lists the store files; `session` names the one the user started;
 * `read` gives each response's model and tokens by id, and the harness's own totals by model when
 * it records them. It gets the file's text and path, and the texts of the
 * files `beside` it. Tokens that no call is recorded for have `calls: 0`. Write `read` from the
 * store, not from the adapter: it is there to disagree.
 *
 * A store with many sessions in one file has `database` in place of `session` and `read`: it gives
 * the same for each session, with its `id`, from an open copy of the file. A harness with both kinds
 * of store has all three.
 */
/** The numbers that follow each other in `bytes`, as protobuf writes them. */
function varints(bytes = Buffer.alloc(0)) {
    const out = [];
    let value = 0n;
    let shift = 0n;
    for (const byte of bytes) {
        value |= BigInt(byte & 0x7f) << shift;
        shift += 7n;
        if (byte < 0x80) {
            out.push(value);
            value = shift = 0n;
        }
    }
    return out;
}

/** The fields of a protobuf message: the number of each, with its values. */
export function protobuf(bytes) {
    const data = Buffer.from(bytes);
    const fields = new Map();
    let at = 0;
    const next = () => {
        const from = at;
        while (data[at] >= 0x80) at++;
        return varints(data.subarray(from, ++at))[0];
    };
    while (at < data.length) {
        const tag = Number(next());
        const type = tag & 7;
        let value;
        if (type === 0) value = next();
        else {
            const length = type === 2 ? Number(next()) : { 1: 8, 5: 4 }[type];
            if (length === undefined) throw new Error('no protobuf message');
            value = data.subarray(at, (at += length));
        }
        fields.set(tag >> 3, [...(fields.get(tag >> 3) ?? []), value]);
    }
    return fields;
}

/** A model without how much it thinks; from the name people see when its id is an internal one. */
function geminiModel(id, shown) {
    let name = id;
    if (!id || /^MODEL_|-default$/.test(id)) {
        name = shown.startsWith('MODEL_') ? '' : shown;
        name = name.split('(')[0].trim().toLowerCase().replaceAll(' ', '-');
        if (name.startsWith('claude')) name = name.replaceAll('.', '-');
    }
    return name.replace(/-(high|medium|low|agent|thinking)$/, '');
}

export const HARNESSES = {
    'claude-code': {
        files() {
            const root = path.join(
                process.env.CLAUDE_CONFIG_DIR ??
                    path.join(homedir(), '.claude'),
                'projects',
            );
            return readdirSync(root, { recursive: true })
                .filter((f) => f.endsWith('.jsonl'))
                .map((f) => path.join(root, f));
        },
        session: (file) =>
            path.basename(
                file.split(`${path.sep}subagents${path.sep}`)[0],
                '.jsonl',
            ),
        read(text) {
            const responses = new Map();
            let own = null;
            for (const line of text.split('\n')) {
                let record;
                try {
                    record = JSON.parse(line);
                } catch {
                    continue;
                }
                if (record.type === 'cost-state') {
                    own = new Map(
                        Object.entries(record.modelUsage ?? {}).map(
                            ([model, u]) => [
                                model,
                                {
                                    input: u.inputTokens,
                                    output: u.outputTokens,
                                    cache_read: u.cacheReadInputTokens,
                                    cache_write: u.cacheCreationInputTokens,
                                },
                            ],
                        ),
                    );
                }
                const { id, model, usage } = record.message ?? {};
                if (
                    record.type !== 'assistant' ||
                    !usage ||
                    model.startsWith('<')
                )
                    continue;
                // A response spans several lines, and only the last has its final output.
                const old = responses.get(id);
                const most = (field, key) =>
                    Math.max(old?.[field] ?? 0, usage[key] ?? 0);
                responses.set(id, {
                    model,
                    calls: 1,
                    input: most('input', 'input_tokens'),
                    output: most('output', 'output_tokens'),
                    cache_read: most('cache_read', 'cache_read_input_tokens'),
                    cache_write: most(
                        'cache_write',
                        'cache_creation_input_tokens',
                    ),
                });
            }
            return { responses, own };
        },
    },
    codex: {
        files() {
            const root =
                process.env.CODEX_HOME ?? path.join(homedir(), '.codex');
            return ['sessions', 'archived_sessions']
                .map((dir) => path.join(root, dir))
                .filter((dir) => existsSync(dir))
                .flatMap((dir) =>
                    readdirSync(dir, { recursive: true })
                        .filter((f) =>
                            /^rollout-.*\.jsonl(\.zst)?$/.test(
                                path.basename(f),
                            ),
                        )
                        .map((f) => path.join(dir, f)),
                );
        },
        session: (file) => path.basename(file).split('.jsonl')[0],
        read(text) {
            const records = text.split('\n').flatMap((line) => {
                try {
                    return [JSON.parse(line)];
                } catch {
                    return [];
                }
            });
            const first = records.find((r) => r.type === 'session_meta');
            const start = first?.payload.subagent_history_start_ordinal ?? 0;
            // OpenAI counts the cached tokens in the input.
            const numbers = (u) => {
                const cache_read = u.cached_input_tokens ?? 0;
                const cache_write = u.cache_write_input_tokens ?? 0;
                const input = u.input_tokens - cache_read - cache_write;
                return {
                    input,
                    output: u.output_tokens,
                    cache_read,
                    cache_write,
                };
            };
            const exact = new Map();
            const counted = new Map();
            const models = new Set();
            let [model, turn, total] = ['', '', null];
            for (const { type, payload, ordinal } of records) {
                if (type === 'turn_context') model = payload.model ?? model;
                if (ordinal < start) continue;
                turn = payload?.turn_id ?? turn;
                if (type === 'token_usage_record') {
                    const used = payload.model ?? model;
                    models.add(used);
                    exact.set(payload.response_id, {
                        model: used,
                        calls: 1,
                        ...numbers(payload.usage),
                    });
                }
                const info = payload?.type === 'token_count' && payload.info;
                if (!info?.last_token_usage) continue;
                // Written again, with the same total, when only the rate limits changed.
                const now = JSON.stringify(info.total_token_usage);
                if (now === total) continue;
                total = now;
                const last = info.last_token_usage;
                if (last.input_tokens + last.output_tokens === 0) continue;
                models.add(model);
                counted.set(`${turn} ${now}`, {
                    model,
                    calls: 1,
                    ...numbers(last),
                });
            }
            // Codex keeps one total for all models.
            const own =
                total && models.size === 1
                    ? new Map([[[...models][0], numbers(JSON.parse(total))]])
                    : null;
            return { responses: exact.size ? exact : counted, own };
        },
    },
    opencode: opencodeStore('opencode', 'OPENCODE_DB', /^opencode.*\.db$/),
    'kilo-code': {
        ...kiloDatabase,
        files: () => [
            ...kiloDatabase.files(),
            ...taskFiles(extensions('kilocode.kilo-code')),
        ],
        session: (file) => path.basename(path.dirname(file)),
        // Its extension counted the cached tokens in the input.
        read: (text, file) => readTask(text, taskHistory(file), true),
    },
    zed: {
        files: () =>
            [
                path.join(
                    process.env.FLATPAK_XDG_DATA_HOME ??
                        process.env.XDG_DATA_HOME ??
                        path.join(homedir(), '.local', 'share'),
                    'zed',
                ),
                path.join(homedir(), 'Library', 'Application Support', 'Zed'),
                path.join(process.env.LOCALAPPDATA ?? homedir(), 'Zed'),
            ]
                .map((root) => path.join(root, 'threads', 'threads.db'))
                .filter((f) => existsSync(f)),
        // A thread has one sum for all its calls, and only says how many there were by its messages.
        database: (db) =>
            db
                .prepare('SELECT id, data_type, data FROM threads')
                .all()
                .map(({ id, data_type, data }) => {
                    const json =
                        data_type === 'zstd' ? zstdDecompressSync(data) : data;
                    const thread = JSON.parse(
                        Buffer.from(json).toString('utf8'),
                    );
                    const u = thread.cumulative_token_usage ?? {};
                    const sum = {
                        model: thread.model?.model ?? '',
                        calls: 0,
                        input: u.input_tokens ?? 0,
                        output: u.output_tokens ?? 0,
                        cache_read: u.cache_read_input_tokens ?? 0,
                        cache_write: u.cache_creation_input_tokens ?? 0,
                    };
                    const some =
                        sum.input +
                            sum.output +
                            sum.cache_read +
                            sum.cache_write >
                        0;
                    return {
                        id,
                        session: id,
                        responses: new Map(some ? [[id, sum]] : []),
                        own: null,
                    };
                }),
    },
    cursor: {
        // Its CLI and the renamed app record no tokens.
        files: () =>
            editorUsers(['Cursor'])
                .map((user) => path.join(user, 'globalStorage', 'state.vscdb'))
                .filter((f) => existsSync(f)),
        // A bubble has its own tokens, and often no model: then it is the one named last.
        database(db) {
            const rows = db
                .prepare(
                    `SELECT key, CAST(value AS TEXT) AS value FROM cursorDiskKV
                     WHERE (key LIKE 'composerData:%' OR key LIKE 'composerConvHeaders:%'
                         OR key LIKE 'bubbleId:%') AND json_valid(value) ORDER BY key`,
                )
                .all();
            const all = new Map(rows.map((r) => [r.key, r.value]));
            const chats = rows.filter((r) => r.key.startsWith('composerData:'));
            return chats.map(({ key, value }) => {
                const id = key.slice('composerData:'.length);
                const about = JSON.parse(value);
                let list = about.fullConversationHeadersOnly ?? [];
                if (!list.length)
                    list = rows
                        .filter((r) =>
                            r.key.startsWith(`composerConvHeaders:${id}:`),
                        )
                        .flatMap((r) => JSON.parse(r.value));
                const named = (name) => (name === 'default' ? '' : name) || '';
                let model = named(about.modelConfig?.modelName);
                const responses = new Map();
                for (const { bubbleId } of list) {
                    const bubble = JSON.parse(
                        all.get(`bubbleId:${id}:${bubbleId}`) ?? '{}',
                    );
                    model = named(bubble.modelInfo?.modelName) || model;
                    const input = bubble.tokenCount?.inputTokens ?? 0;
                    const output = bubble.tokenCount?.outputTokens ?? 0;
                    if (bubble.type !== 1 && input + output > 0)
                        responses.set(bubbleId, {
                            model,
                            calls: 1,
                            input,
                            output,
                            cache_read: 0,
                            cache_write: 0,
                        });
                }
                return { id, session: id, responses, own: null };
            });
        },
    },
    'copilot-vscode': {
        files() {
            const inside = (dir) =>
                existsSync(dir)
                    ? readdirSync(dir).map((f) => path.join(dir, f))
                    : [];
            return editorUsers(['Code', 'Code - Insiders', 'VSCodium'])
                .flatMap((user) => [
                    ...inside(path.join(user, 'workspaceStorage')).map((w) =>
                        path.join(w, 'chatSessions'),
                    ),
                    path.join(user, 'globalStorage', 'emptyWindowChatSessions'),
                    path.join(user, 'globalStorage', 'transferredChatSessions'),
                ])
                .flatMap(inside)
                .filter(
                    (f) =>
                        f.endsWith('.jsonl') ||
                        (f.endsWith('.json') && !existsSync(`${f}l`)),
                );
        },
        session: (file) => path.basename(file).replace(/\.jsonl?$/, ''),
        beside: (file) =>
            path.basename(path.dirname(file)) === 'chatSessions'
                ? [path.join(file, '..', '..', 'workspace.json')]
                : [],
        read(text) {
            let session = {};
            // The log of changes; the older format is the object itself.
            for (const line of text.split('\n').filter((l) => l.trim())) {
                let entry;
                try {
                    entry = JSON.parse(line);
                } catch {
                    continue;
                }
                const { kind, k, v, i } = entry;
                if (kind === undefined) session = entry;
                else if (kind === 0) session = v;
                else {
                    const parent = k
                        .slice(0, -1)
                        .reduce((at, n) => at[n], session);
                    const last = k.at(-1);
                    if (kind === 1) parent[last] = v;
                    else if (kind === 3) delete parent[last];
                    else
                        parent[last] = [
                            ...(parent[last] ?? []).slice(0, i),
                            ...(v ?? []),
                        ];
                }
            }
            const named = (name = '') => {
                const model = name.split('/').at(-1);
                return model.startsWith('claude-')
                    ? model.replaceAll('.', '-')
                    : model;
            };
            const none = { input: 0, output: 0, cache_read: 0, cache_write: 0 };
            const responses = new Map();
            for (const r of session.requests ?? []) {
                const about = r.result?.metadata ?? {};
                const picked = named(r.modelId);
                const model =
                    (picked === 'auto' ? '' : picked) ||
                    named(about.resolvedModel) ||
                    named(session.inputState?.selectedModel?.identifier);
                const rounds = about.toolCallRounds ?? [];
                for (const { id } of rounds)
                    responses.set(id, { model, calls: 1, ...none });
                const parts = r.response ?? [];
                if (!rounds.length && parts.length)
                    responses.set(r.responseId, { model, calls: 1, ...none });
                // Each subagent counts as one call: how many it made isn't recorded.
                for (const { toolSpecificData: data, toolCallId } of parts)
                    if (data?.kind === 'subagent')
                        responses.set(toolCallId, {
                            model: named(data.modelId),
                            calls: 1,
                            ...none,
                        });
                const totals = r.modelTotals?.map((t) => ({
                    model: named(t.model),
                    input:
                        t.inputTokens < t.cachedTokens
                            ? t.inputTokens
                            : t.inputTokens - t.cachedTokens,
                    output: t.outputTokens,
                    cache_read: t.cachedTokens,
                })) ?? [
                    {
                        model,
                        input: r.promptTokens || about.promptTokens || 0,
                        output: r.completionTokens || about.outputTokens || 0,
                    },
                ];
                for (const [n, sum] of totals.entries())
                    if (sum.input || sum.output || sum.cache_read)
                        responses.set(`${r.requestId} ${n}`, {
                            calls: 0,
                            ...none,
                            ...sum,
                        });
            }
            return { responses, own: null };
        },
    },
    antigravity: {
        files: () =>
            ['-cli', '', '-ide', '-acp']
                .map((app) =>
                    path.join(
                        homedir(),
                        '.gemini',
                        `antigravity${app}`,
                        'conversations',
                    ),
                )
                .filter((dir) => existsSync(dir))
                .flatMap((dir) =>
                    readdirSync(dir)
                        .filter((name) => name.endsWith('.db'))
                        .map((name) => path.join(dir, name)),
                ),
        // One conversation per database. Each answer has its tokens, those of the attempts that
        // failed before it, and the tokens of a summary are in the step that made it.
        database(db, file) {
            const tables = db
                .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
                .all()
                .map((t) => t.name);
            if (!tables.includes('gen_metadata')) return [];
            const responses = new Map();
            const add = (key, model, calls, stats) => {
                const n = (field) => Number(stats?.get(field)?.[0] ?? 0);
                const used = {
                    input: n(2),
                    output: stats?.has(3) ? n(3) : n(9) + n(10),
                    cache_read: n(5),
                    cache_write: n(4),
                };
                if (Object.values(used).some((tokens) => tokens > 0))
                    responses.set(key, { model, calls, ...used });
            };
            const inside = (fields, n) =>
                fields?.get(n) && protobuf(fields.get(n)[0]);
            const text = (fields, n) => fields?.get(n)?.[0].toString() ?? '';
            const rows = db.prepare('SELECT idx, data FROM gen_metadata').all();
            const models = [];
            for (const { idx, data } of rows) {
                const answer = protobuf(data);
                const chat = inside(answer, 1);
                const model = geminiModel(text(chat, 19), text(chat, 21));
                const stats = inside(chat, 4);
                const key = text(stats, 11) || `${file} answer ${idx}`;
                if (responses.has(key)) continue;
                add(key, model, 1, stats);
                models.push([Number(varints(answer.get(2)?.[0])[0]), model]);
                (chat?.get(17) ?? []).map(protobuf).forEach((attempt, n) => {
                    if (attempt.get(5)?.[0])
                        add(`${key} ${n}`, model, 0, inside(attempt, 2));
                });
            }
            const summaries = db
                .prepare('SELECT idx, metadata FROM steps WHERE step_type = 23')
                .all();
            for (const { idx, metadata } of summaries) {
                const meta = protobuf(metadata ?? Buffer.alloc(0));
                const by = inside(meta, 24);
                const before = models.filter(([at, m]) => m && at <= idx);
                const model =
                    geminiModel(text(by, 8), text(by, 20)) ||
                    before.at(-1)?.[1] ||
                    '';
                add(`${file} summary ${idx}`, model, 0, inside(meta, 9));
            }
            return [{ session: file, responses, own: null }];
        },
    },
    'copilot-cli': {
        // Only the current folder, not those of older versions.
        files() {
            const root = path.join(
                process.env.COPILOT_HOME ?? path.join(homedir(), '.copilot'),
                'session-state',
            );
            if (!existsSync(root)) return [];
            return readdirSync(root)
                .map((id) => path.join(root, id, 'events.jsonl'))
                .filter((f) => existsSync(f));
        },
        session: (file) => path.basename(path.dirname(file)),
        beside(file) {
            const dir = path.dirname(file);
            const number = (f) =>
                Number(f.match(/^events\.(\d+)\.jsonl$/)?.[1]);
            const archives = readdirSync(dir)
                .filter((f) => number(f) >= 0)
                .sort((a, b) => number(a) - number(b));
            return ['workspace.yaml', ...archives].map((f) =>
                path.join(dir, f),
            );
        },
        read(text, file, about, ...archives) {
            const responses = new Map();
            const named = (name = '') =>
                name.startsWith('claude-') ? name.replaceAll('.', '-') : name;
            const tokens = (u) => {
                const cache_read = u.cacheReadTokens ?? 0;
                const cache_write = u.cacheWriteTokens ?? 0;
                return {
                    input: (u.inputTokens ?? 0) - cache_read - cache_write,
                    output: u.outputTokens ?? 0,
                    cache_read,
                    cache_write,
                };
            };
            const add = (id, more) =>
                responses.set(id, {
                    model: '',
                    calls: 0,
                    input: 0,
                    output: 0,
                    cache_read: 0,
                    cache_write: 0,
                    ...responses.get(id),
                    ...more,
                });
            let model = '';
            let recorded = false;
            const last = {};
            const lines = [...archives, text].join('\n').split('\n');
            for (const [n, line] of lines.entries()) {
                let event;
                try {
                    event = JSON.parse(line);
                } catch {
                    continue;
                }
                if (event.checkpoint && archives.length) continue;
                const { type, data } = event;
                model = data?.selectedModel ?? data?.newModel ?? model;
                if (type === 'session.usage_record') {
                    recorded = true;
                    const u = data.usage;
                    const same = data.apiCallIdFromUsageId;
                    const id =
                        u.apiCallId ??
                        (same ? u.accounting.usageId : `line ${n}`);
                    add(id, { model: named(u.model), ...tokens(u) });
                } else if (type === 'assistant.message') {
                    const id = data.apiCallId ?? data.messageId;
                    const known = responses.get(id)?.model;
                    add(id, {
                        model: known || named(data.model ?? model),
                        calls: 1,
                    });
                } else if (type === 'session.shutdown' && !recorded) {
                    // Sums that go on after a resume, unless they are lower: then they began again.
                    for (const [name, m] of Object.entries(data.modelMetrics)) {
                        const old = last[name];
                        const on =
                            old && old.inputTokens <= m.usage.inputTokens;
                        const [now, before] = [m.usage, on ? old : {}].map(
                            tokens,
                        );
                        for (const f of Object.keys(now)) now[f] -= before[f];
                        add(`line ${n} ${name}`, {
                            model: named(name),
                            ...now,
                        });
                        last[name] = m.usage;
                    }
                }
            }
            return { responses, own: null };
        },
    },
    goose: {
        files() {
            const root = process.env.GOOSE_PATH_ROOT
                ? path.join(process.env.GOOSE_PATH_ROOT, 'data')
                : path.join(
                      process.env.XDG_DATA_HOME ??
                          path.join(homedir(), '.local', 'share'),
                      'goose',
                  );
            const sessions = path.join(root, 'sessions');
            if (!existsSync(sessions)) return [];
            const files = readdirSync(sessions);
            return files
                .filter((f) =>
                    files.includes('sessions.db')
                        ? f === 'sessions.db'
                        : f.endsWith('.jsonl'),
                )
                .map((f) => path.join(sessions, f));
        },
        session: (file) => path.basename(file, '.jsonl'),
        // The files from before the database only have a sum, without the cache or the model.
        read(text) {
            const about = JSON.parse(text.split('\n')[0]);
            const sum = {
                model: '',
                calls: 0,
                input: about.accumulated_input_tokens ?? 0,
                output: about.accumulated_output_tokens ?? 0,
                cache_read: 0,
                cache_write: 0,
            };
            const some = sum.input + sum.output > 0;
            return { responses: new Map(some ? [[text, sum]] : []), own: null };
        },
        database(db) {
            const numbers = (row, prefix) => {
                const n = (field) => row[`${prefix}${field}_tokens`] ?? 0;
                return {
                    // goose counts the cached tokens in the input.
                    input: Math.max(
                        n('input') - n('cache_read') - n('cache_write'),
                        0,
                    ),
                    output: n('output'),
                    cache_read: n('cache_read'),
                    cache_write: n('cache_write'),
                };
            };
            const ledger = db
                .prepare(`SELECT name FROM pragma_table_info('usage_ledger')`)
                .all().length;
            return db
                .prepare(
                    `SELECT * FROM sessions WHERE session_type <> 'hidden'`,
                )
                .all()
                .map((session) => {
                    const { id } = session;
                    const model =
                        JSON.parse(session.model_config_json || '{}')
                            .model_name ?? '';
                    const all = numbers(session, 'accumulated_');
                    const rows = ledger
                        ? db
                              .prepare(
                                  'SELECT * FROM usage_ledger WHERE session_id = ?',
                              )
                              .all(id)
                        : [];
                    const responses = new Map(
                        rows.map((row) => [
                            `${id} ${row.id}`,
                            {
                                model: row.model ?? model,
                                calls:
                                    row.cost_source === 'carried_forward'
                                        ? 0
                                        : 1,
                                ...numbers(row, ''),
                            },
                        ]),
                    );
                    const some = Object.values(all).some((v) => v > 0);
                    if (!rows.length && some)
                        responses.set(id, { model, calls: 0, ...all });
                    // goose keeps one total for all models.
                    const models = new Set(
                        [...responses.values()].map((r) => r.model),
                    );
                    const own =
                        models.size === 1
                            ? new Map([[[...models][0], all]])
                            : null;
                    return { id, session: id, responses, own };
                });
        },
    },
    cline: {
        files() {
            const data =
                process.env.CLINE_DATA_DIR ??
                path.join(
                    process.env.CLINE_DIR ?? path.join(homedir(), '.cline'),
                    'data',
                );
            const sessions =
                process.env.CLINE_SESSION_DATA_DIR ??
                path.join(data, 'sessions');
            const messages = existsSync(sessions)
                ? readdirSync(sessions, { recursive: true })
                      .filter((f) => f.endsWith('.messages.json'))
                      .map((f) => path.join(sessions, f))
                      .filter((f) => !manifest(f).metadata?.importedFrom)
                : [];
            const roots = [
                ...extensions('saoudrizwan.claude-dev'),
                ...extensions('saoudrizwan.cline-nightly'),
                data,
            ];
            return [...messages, ...taskFiles(roots)];
        },
        // A subagent is in the folder of its parent.
        session: (file) => path.basename(path.dirname(file)),
        read: (text, file) =>
            file.endsWith('ui_messages.json')
                ? readTask(text, taskHistory(file), false)
                : readTalk(text, manifest(file).model),
    },
    qwen: {
        files() {
            const roots = [
                process.env.QWEN_HOME ?? path.join(homedir(), '.qwen'),
                process.env.QWEN_RUNTIME_DIR,
            ];
            return [...new Set(roots)]
                .filter((r) => r && existsSync(path.join(r, 'projects')))
                .map((r) => path.join(r, 'projects'))
                .flatMap((dir) =>
                    readdirSync(dir, { recursive: true })
                        .filter((f) =>
                            /[\\/](chats([\\/]archive)?[\\/][\da-f-]{32,36}|subagents[\\/].*)\.jsonl$/i.test(
                                f,
                            ),
                        )
                        .map((f) => path.join(dir, f)),
                );
        },
        session(file) {
            const [, parent] =
                file.split(`${path.sep}subagents${path.sep}`) ?? [];
            return parent
                ? parent.split(path.sep)[0]
                : path.basename(file, '.jsonl');
        },
        beside: (file) =>
            ['.telemetry.json', '.meta.json'].map((suffix) =>
                file.replace(/\.jsonl$/, suffix),
            ),
        read(text, file, telemetry = '', metadata = '') {
            const meta = JSON.parse(metadata || '{}');
            const responses = new Map();
            // The prompt has the cached tokens in it. Reasoning can be beside the output.
            const add = (id, model, calls, prompt, cached, total) =>
                responses.set(id, {
                    model,
                    calls,
                    input: prompt - cached,
                    output: total - prompt,
                    cache_read: cached,
                    cache_write: 0,
                });
            const lines = `${text}\n${telemetry}`.split('\n');
            for (const line of lines) {
                let r;
                try {
                    r = JSON.parse(line);
                } catch {
                    continue;
                }
                const u = r.usageMetadata;
                if (r.type === 'assistant' && u?.promptTokenCount !== undefined)
                    add(
                        r.uuid,
                        r.model ?? meta.model ?? '',
                        1,
                        u.promptTokenCount,
                        u.cachedContentTokenCount ?? 0,
                        u.totalTokenCount,
                    );
                // Requests outside the conversation have no assistant record.
                const e = r.systemPayload?.uiEvent;
                if (
                    e?.['event.name'] === 'qwen-code.api_response' &&
                    (e.timing_excluded ||
                        e.permission_classifier ||
                        e.prompt_id?.startsWith('compress-'))
                )
                    add(
                        r.uuid,
                        e.model,
                        0,
                        e.input_token_count,
                        e.cached_content_token_count ?? 0,
                        e.total_token_count,
                    );
            }
            return { responses, own: null };
        },
    },
    droid: {
        // The tokens are not in the transcript but beside it, one sum for the session.
        files() {
            const root = path.join(homedir(), '.factory', 'sessions');
            if (!existsSync(root)) return [];
            return readdirSync(root, { recursive: true })
                .filter((f) => f.endsWith('.jsonl'))
                .map((f) => path.join(root, f));
        },
        session: (file) => path.basename(file, '.jsonl'),
        beside: (file) => [file.replace(/\.jsonl$/, '.settings.json')],
        read(text, file, beside = '') {
            const settings = JSON.parse(beside || '{}');
            const u = settings.tokenUsage ?? {};
            const sum = {
                calls: 0,
                input: u.inputTokens ?? 0,
                output: u.outputTokens ?? 0,
                cache_read: u.cacheReadTokens ?? 0,
                cache_write: u.cacheCreationTokens ?? 0,
            };
            // The transcript names the model of each response; the settings the one chosen last.
            const named = [...text.matchAll(/"modelId":"([^"]+)"/g)];
            const models = [...new Set(named.map((m) => m[1]))];
            const model =
                models.length > 1 ? '' : (models[0] ?? settings.model ?? '');
            const used = Object.values(sum).some((n) => n > 0);
            return {
                responses: new Map(
                    used ? [[text.split('\n')[0], { model, ...sum }]] : [],
                ),
                own: null,
            };
        },
    },
    continue: {
        files() {
            const root = path.join(
                process.env.CONTINUE_GLOBAL_DIR ??
                    path.join(homedir(), '.continue'),
                'sessions',
            );
            if (!existsSync(root)) return [];
            return readdirSync(root)
                .filter((f) => f.endsWith('.json') && f !== 'sessions.json')
                .map((f) => path.join(root, f));
        },
        session: (file) => path.basename(file, '.json'),
        read(text) {
            const session = JSON.parse(text);
            const numbers = (u) => ({
                input: u?.promptTokens ?? 0,
                output: u?.completionTokens ?? 0,
                cache_read: u?.promptTokensDetails?.cachedTokens ?? 0,
                cache_write: u?.promptTokensDetails?.cacheWriteTokens ?? 0,
            });
            const used = (n) => Object.values(n).some((x) => x > 0);
            const responses = new Map();
            // What the session's sum has more than its messages: no message is recorded for it.
            const rest = numbers(session.usage);
            const models = new Set();
            const before = createHash('sha256');
            for (const item of session.history) {
                const { message } = item;
                before.update(JSON.stringify(message));
                if (
                    message.role !== 'assistant' ||
                    message.content === item.conversationSummary
                )
                    continue;
                const model =
                    item.promptLogs?.[0]?.modelTitle ??
                    session.chatModelTitle ??
                    '';
                models.add(model);
                const n = numbers(message.usage);
                if (!used(n)) continue;
                for (const f in rest) rest[f] = Math.max(0, rest[f] - n[f]);
                // A fork has the same messages up to here.
                responses.set(before.copy().digest('hex'), {
                    model,
                    calls: 1,
                    ...n,
                });
            }
            if (models.size && used(rest))
                responses.set(session.sessionId, {
                    model: models.size === 1 ? [...models][0] : '',
                    calls: 0,
                    ...rest,
                });
            return { responses, own: null };
        },
    },
    vibe: {
        // Only the default folder. The adapter takes the sum from the session's state; this takes the
        // copy in `meta.json`, which Vibe writes since 3.2.9, or the one of version 2.
        files() {
            const root = path.join(
                process.env.VIBE_HOME ?? path.join(homedir(), '.vibe'),
                'logs',
                'session',
            );
            const inEach = (dir, name) =>
                existsSync(dir)
                    ? readdirSync(dir)
                          .map((d) => path.join(dir, d, name))
                          .filter((f) => existsSync(f))
                    : [];
            return [
                ...inEach(path.join(root, 'unified'), 'CURRENT'),
                ...inEach(root, 'messages.jsonl'),
            ];
        },
        session: (file) => path.basename(path.dirname(file)),
        beside: (file) => [path.join(path.dirname(file), 'meta.json')],
        read(text, file, metadata = '') {
            const meta = JSON.parse(metadata || '{}');
            const { token_usage: now, stats: old } = meta;
            const input = now?.input_tokens ?? old?.session_prompt_tokens ?? 0;
            const cache_read =
                now?.cached_input_tokens ?? old?.session_cached_tokens ?? 0;
            const output =
                now?.output_tokens ?? old?.session_completion_tokens ?? 0;
            const responses = new Map();
            if (input || output)
                responses.set(meta.session_id, {
                    // The one the session began with.
                    model:
                        meta.config?.model_name ??
                        meta.config?.active_model ??
                        '',
                    calls: 0,
                    input: input - cache_read,
                    output,
                    cache_read,
                    cache_write: 0,
                });
            return { responses, own: null };
        },
    },
    grok: {
        // The adapter adds up `usage.json`. This adds up the end of each turn in the updates, which says
        // the same. A subagent's tokens are in the turn that started it.
        files() {
            const root = path.join(
                process.env.GROK_HOME ?? path.join(homedir(), '.grok'),
                'sessions',
            );
            if (!existsSync(root)) return [];
            return readdirSync(root, { recursive: true })
                .filter((f) => path.basename(f) === 'updates.jsonl')
                .map((f) => path.join(root, f));
        },
        session: (file) => path.basename(path.dirname(file)),
        beside: (file) =>
            ['summary.json', 'usage.json', 'events.jsonl'].map((f) =>
                path.join(path.dirname(file), f),
            ),
        read(text, file, about = '') {
            const summary = JSON.parse(about || '{}');
            const responses = new Map();
            if (summary.session_kind?.startsWith('subagent'))
                return { responses, own: null };
            const forked = Date.parse(summary.forked_at ?? '1970-01-01');
            for (const line of text.split('\n')) {
                if (!line.includes('"turn_completed"')) continue;
                const { params } = JSON.parse(line);
                const at = params._meta?.agentTimestampMs;
                const { usage, prompt_id } = params.update;
                if (!usage || at <= forked) continue;
                const each = Object.entries(usage.modelUsage ?? {});
                if (!each.length) each.push([usage.primaryModelId, usage]);
                for (const [name, u] of each) {
                    const cache_read = u.cachedReadTokens ?? 0;
                    const cache_write = u.cacheCreationTokens ?? 0;
                    responses.set(`${prompt_id} ${at} ${name}`, {
                        model: name.replace(/^(grok-\d.*)-build$/, '$1'),
                        calls: 0,
                        input: u.inputTokens - cache_read - cache_write,
                        output: u.outputTokens ?? 0,
                        cache_read,
                        cache_write,
                    });
                }
            }
            return { responses, own: null };
        },
    },
    aider: {
        // Run this in the project. Its file has all its sessions, which are counted together here.
        files() {
            const file = path.resolve(
                process.env.AIDER_CHAT_HISTORY_FILE ?? '.aider.chat.history.md',
            );
            return existsSync(file) ? [file] : [];
        },
        session: (file) => file,
        read(text) {
            const responses = new Map();
            let model = '';
            text.split(/\r?\n/).forEach((line, at) => {
                if (line.startsWith('# aider chat started at ')) model = '';
                const named = /^> (?:Main model|Models?): (.+?)⚡? with /u;
                model = named.exec(line)?.[1] ?? model;
                if (!line.startsWith('> Tokens: ')) return;
                const number = (what) => {
                    const found = new RegExp(`([\\d.,]+)(k?) ${what}`).exec(
                        line,
                    );
                    if (!found) return 0;
                    const n = Number(found[1].replaceAll(',', ''));
                    return Math.round(n * (found[2] ? 1000 : 1));
                };
                const cache_write = number('cache write');
                const cache_read = number('cache(?:d| hit)');
                const input = number('sent') - cache_write;
                responses.set(`${line} ${at}`, {
                    model,
                    calls: 1,
                    input: input < cache_read ? input : input - cache_read,
                    output: number('received'),
                    cache_read,
                    cache_write,
                });
            });
            return { responses, own: null };
        },
    },
    devin: {
        files() {
            const data = [
                process.env.XDG_DATA_HOME ??
                    path.join(homedir(), '.local', 'share'),
                ...(process.env.APPDATA ? [process.env.APPDATA] : []),
            ];
            return [
                ...(process.env.DEVIN_SESSIONS_DIR
                    ? [process.env.DEVIN_SESSIONS_DIR]
                    : []),
                ...data.flatMap((dir) =>
                    ['cli', 'cli-federal'].map((b) =>
                        path.join(dir, 'devin', b),
                    ),
                ),
            ]
                .map((dir) => path.join(dir, 'sessions.db'))
                .filter((f) => existsSync(f));
        },
        // Every request has tokens. Only one that the current conversation has is a call.
        database(db) {
            const nodes = db.prepare(
                `SELECT node_id AS id, parent_node_id AS parent, chat_message AS message
                 FROM message_nodes WHERE session_id = ? ORDER BY node_id`,
            );
            return db
                .prepare(
                    'SELECT id, model, main_chain_id AS tip FROM sessions WHERE hidden = 0',
                )
                .all()
                .map(({ id, model, tip }) => {
                    const all = nodes.all(id);
                    const parents = new Map(all.map((n) => [n.id, n.parent]));
                    const chain = new Set();
                    for (let at = tip; parents.has(at); at = parents.get(at)) {
                        if (chain.has(at)) break;
                        chain.add(at);
                    }
                    const responses = new Map();
                    for (const node of all) {
                        const message = JSON.parse(node.message);
                        const about = message?.metadata;
                        const u = about?.metrics;
                        if (message?.role !== 'assistant' || !u) continue;
                        const key = about.request_id ?? `${id} ${node.id}`;
                        const own = about.generation_model ?? '';
                        const name = (
                            own && !own.startsWith('MODEL_') ? own : model
                        )
                            .replace(/-(xhigh|high|medium|low)$/, '')
                            .replace(/^gpt-(\d+)-(\d)(?=-|$)/, 'gpt-$1.$2');
                        const live = chain.size === 0 || chain.has(node.id);
                        const call = live && name !== 'compactor' ? 1 : 0;
                        responses.set(key, {
                            model: name,
                            calls: Math.max(
                                call,
                                responses.get(key)?.calls ?? 0,
                            ),
                            input: u.input_tokens ?? 0,
                            output: u.output_tokens ?? 0,
                            cache_read: u.cache_read_tokens ?? 0,
                            cache_write: u.cache_creation_tokens ?? 0,
                        });
                    }
                    return { id, session: id, responses, own: null };
                });
        },
    },
};

/** Adds the numbers of `from` to those of `model` in `totals`. */
function add(totals, model, from) {
    const sum = totals.get(model) ?? {};
    for (const f of FIELDS) sum[f] = (sum[f] ?? 0) + (from[f] ?? 0);
    totals.set(model, sum);
}

const same = (a, b) =>
    a.size === b.size &&
    [...a].every(([model, n]) =>
        FIELDS.every((f) => n[f] === b.get(model)?.[f]),
    );

/**
 * `files`: `{ session, responses, own, stored }` for each store file, or each session of a database,
 * where `stored` is aioptim's numbers by model, or null when it hasn't read the file as it is now.
 */
export function compare(files) {
    const sessions = new Map();
    for (const file of files) {
        for (const id of file.responses.keys()) {
            if (!sessions.has(id)) sessions.set(id, new Set());
            sessions.get(id).add(file.session);
        }
    }
    const copied = new Set(
        [...sessions.values()].filter((s) => s.size > 1).flatMap((s) => [...s]),
    );
    const out = {
        compared: 0,
        copied: copied.size,
        changed: 0,
        differ: [],
        counted: new Map(),
        stored: new Map(),
        own: new Map(),
        countedWithOwn: new Map(),
    };
    const withOwn = new Set(files.filter((f) => f.own).map((f) => f.session));
    for (const { session, responses, own, stored } of files) {
        if (copied.has(session)) continue;
        const counted = new Map();
        for (const r of responses.values()) add(counted, r.model, r);
        for (const [model, n] of counted) {
            if (withOwn.has(session)) add(out.countedWithOwn, model, n);
        }
        for (const [model, n] of own ?? []) add(out.own, model, n);
        if (!stored) {
            out.changed += 1;
            continue;
        }
        out.compared += 1;
        for (const [model, n] of counted) add(out.counted, model, n);
        for (const [model, n] of stored) add(out.stored, model, n);
        if (!same(counted, stored)) out.differ.push(session);
    }
    return out;
}

/**
 * aioptim's numbers for a store file of that size, or for one session in it: null when it read
 * another version of the file.
 */
function stored(db, file, size, session = null) {
    const row = db
        .prepare('SELECT id, size FROM files WHERE path = ?')
        .get(file);
    if (!row || row.size !== size) return null;
    const usage = db
        .prepare(
            `SELECT u.* FROM usage u JOIN sessions s ON s.id = u.session
             WHERE s.file = ? AND s.session = coalesce(?, s.session)`,
        )
        .all(row.id, session);
    const totals = new Map();
    // aioptim keeps the writes that last an hour apart; the store's number has both.
    for (const u of usage)
        add(totals, u.model, {
            ...u,
            cache_write: u.cache_write + u.cache_write_1h,
        });
    return totals;
}

/** What `harness` counts in a store file, next to aioptim's numbers in `db`. */
function count(harness, db, file) {
    const bytes = readFileSync(file);
    if (
        !harness.database ||
        !bytes.toString('latin1', 0, 15).startsWith('SQLite format')
    ) {
        const text = file.endsWith('.zst') ? zstdDecompressSync(bytes) : bytes;
        const beside = (harness.beside?.(file) ?? []).map((f) =>
            existsSync(f) ? readFileSync(f) : Buffer.alloc(0),
        );
        const size = [bytes, ...beside].reduce((n, b) => n + b.length, 0);
        return [
            {
                session: harness.session(file),
                ...harness.read(
                    text.toString('utf8'),
                    file,
                    ...beside.map((b) => b.toString('utf8')),
                ),
                stored: stored(db, file, size),
            },
        ];
    }
    // Opening a database can write next to it, so only a copy is opened. Its latest writes can be
    // in the `-wal` file.
    const parts = ['', '-wal'].filter((part) => existsSync(file + part));
    const temp = mkdtempSync(path.join(tmpdir(), 'count-tokens-'));
    try {
        const copy = path.join(temp, 'copy.db');
        for (const part of parts) copyFileSync(file + part, copy + part);
        const size = parts
            .map((part) => statSync(copy + part).size)
            .reduce((a, b) => a + b);
        const store = new DatabaseSync(copy);
        try {
            return harness.database(store, file).map((session) => ({
                ...session,
                stored: stored(db, file, size, session.id),
            }));
        } finally {
            store.close();
        }
    } finally {
        rmSync(temp, { recursive: true, force: true });
    }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
    const harness = HARNESSES[process.argv[2]];
    if (!harness || !process.env.AIOPTIM_HOME) {
        console.error(
            `usage: AIOPTIM_HOME=<scanned folder> node tools/scripts/count-tokens.mjs ` +
                `<${Object.keys(HARNESSES).join('|')}>`,
        );
        process.exit(2);
    }
    const db = new DatabaseSync(
        path.join(process.env.AIOPTIM_HOME, 'aioptim.db'),
        {
            readOnly: true,
        },
    );
    const result = compare(
        harness.files().flatMap((file) => count(harness, db, file)),
    );
    console.log(
        `${result.compared} files or sessions compared, ${result.changed} changed or not scanned, ` +
            `${result.copied} sessions with copied responses left out`,
    );
    console.log('\nCounted here, and by aioptim:');
    for (const [model, n] of result.counted) {
        console.log(`  ${model}`);
        for (const f of FIELDS)
            console.log(
                `    ${f}: ${n[f]}, ${result.stored.get(model)?.[f] ?? 0}`,
            );
    }
    if (result.own.size) {
        console.log("\nCounted here, as a share of the harness's own totals:");
        for (const [model, own] of result.own) {
            const n = result.countedWithOwn.get(model);
            const share = (f) =>
                own[f]
                    ? `${((100 * (n?.[f] ?? 0)) / own[f]).toFixed(1)}%`
                    : '-';
            console.log(
                `  ${model}: ${FIELDS.slice(1)
                    .map((f) => `${f} ${share(f)}`)
                    .join(', ')}`,
            );
        }
    }
    if (result.differ.length) {
        console.error(
            `\n${result.differ.length} differ, in sessions:\n${[...new Set(result.differ)].join('\n')}`,
        );
        process.exit(1);
    }
}
