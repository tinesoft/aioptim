// Fails when a tracked file looks like it holds private data: a session transcript, a home folder,
// a Claude Code project folder or a secret. The repo is public, and a pushed file stays in its history.
//
// It can't tell a private total from any other number: see CONTRIBUTING.md, "Reviewing".
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

/** User names that belong to nobody here: placeholders, containers, and names in quoted public sources. */
const HOMES = new Set([
    '...',
    'fixture',
    'gauthier',
    'me',
    'node',
    'oleg',
    'u',
    'user',
    'x',
    'yk',
]);
/** Made-up project folders. */
const PROJECTS = /^-(tmp|work)-(demo|gone)$/;
/** Made-up keys: AWS's documented example, and those the redaction tests use. */
const KEYS = new Set([
    'AKIAIOSFODNN7EXAMPLE',
    'ghp_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8',
    'sk-ant-api03-hJ7qX2vL9mRt4WbZhJ7qX2vL9mRt4WbZ',
]);

const RULES = [
    {
        what: 'a home folder',
        find: /(?:\/|%2F|\\+)(?:home|Users)(?:\/|%2F|\\+)([\w.-]+)/g,
        known: (name) => HOMES.has(name),
    },
    {
        what: 'a Claude Code project folder',
        find: /projects\/(-[\w-]+)/g,
        known: (name) => PROJECTS.test(name),
    },
    {
        what: 'a secret',
        find: /\b(sk-[\w-]{20,}|gh[pousr]_[A-Za-z0-9]{36}|github_pat_\w{40,}|(?:AKIA|ASIA)[A-Z2-7]{16}|npm_[A-Za-z0-9]{36})/g,
        known: (key) => KEYS.has(key),
    },
    {
        what: 'a private key',
        find: /-----BEGIN [A-Z ]*PRIVATE KEY-----\s+([\w+/=]{40,})/g,
        known: () => false,
    },
];

/** Problems found, given each tracked file's text. They name the line, never the match. */
export function check(files) {
    const problems = [];
    for (const [file, text] of files) {
        if (/\.jsonl(\.zst)?$/.test(file)) {
            problems.push(
                `${file}: looks like a session transcript. Build the session with \`Transcript\` ` +
                    '(CONTRIBUTING.md, Testing)',
            );
        }
        for (const { what, find, known } of RULES) {
            for (const match of text.matchAll(find)) {
                if (known(match[1])) continue;
                const line = text.slice(0, match.index).split('\n').length;
                problems.push(
                    `${file}:${line}: looks like ${what}. Take it out, or, when it is made up, ` +
                        'use a value tools/scripts/check-private.mjs knows',
                );
            }
        }
    }
    return problems;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
    const names = execFileSync('git', ['ls-files', '-z'], { encoding: 'utf8' })
        .split('\0')
        .filter(Boolean);
    const files = new Map();
    for (const name of names) {
        try {
            const text = readFileSync(name, 'utf8');
            files.set(name, text.includes('\0') ? '' : text);
        } catch (e) {
            // Deleted, but not staged yet; or a link to a folder.
            if (e.code !== 'ENOENT' && e.code !== 'EISDIR') throw e;
        }
    }
    const problems = check(files);
    if (problems.length) {
        console.error(problems.join('\n'));
        process.exit(1);
    }
}
