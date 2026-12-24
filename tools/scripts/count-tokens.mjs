// Counts the tokens in a harness's own store, without aioptim's adapter, and compares them with
// what aioptim stored. It only reads, and prints totals and session ids, never text. The totals are
// private: put ratios in a ticket, not these numbers.
//
//   export AIOPTIM_HOME=$(mktemp -d)
//   pnpm nx run aioptim:run
//   node tools/scripts/count-tokens.mjs claude-code
//
// Sessions that share a response, as a fork or a resumed session does, are left out: aioptim counts
// the copy once, and the harness's own totals can cover both. So are files that changed since the scan.
// Exits with 1 when a session differs from aioptim's numbers.
import { readFileSync, readdirSync } from 'node:fs';
import { homedir } from 'node:os';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { fileURLToPath } from 'node:url';

const FIELDS = ['calls', 'input', 'output', 'cache_read', 'cache_write'];

/**
 * One entry per harness. `files` lists the store files; `session` names the one the user started;
 * `read` gives each response's model and tokens by id, and the harness's own totals by model when
 * it records them. Write `read` from the store, not from the adapter: it is there to disagree.
 */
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
 * `files`: `{ session, responses, own, stored }` for each store file, where `stored` is aioptim's
 * numbers by model, or null when it hasn't read the file as it is now.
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

/** aioptim's numbers for a store file of that size: null when it read another version of it. */
function stored(db, file, size) {
    const row = db
        .prepare('SELECT id, size FROM files WHERE path = ?')
        .get(file);
    if (!row || row.size !== size) return null;
    const usage = db
        .prepare(
            `SELECT u.* FROM usage u JOIN sessions s ON s.id = u.session WHERE s.file = ?`,
        )
        .all(row.id);
    const totals = new Map();
    // aioptim keeps the writes that last an hour apart; the store's number has both.
    for (const u of usage)
        add(totals, u.model, {
            ...u,
            cache_write: u.cache_write + u.cache_write_1h,
        });
    return totals;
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
        harness.files().map((file) => {
            const bytes = readFileSync(file);
            return {
                session: harness.session(file),
                ...harness.read(bytes.toString('utf8')),
                stored: stored(db, file, bytes.length),
            };
        }),
    );
    console.log(
        `${result.compared} files compared, ${result.changed} changed or not scanned, ` +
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
            `\n${result.differ.length} files differ, in sessions:\n${[...new Set(result.differ)].join('\n')}`,
        );
        process.exit(1);
    }
}
