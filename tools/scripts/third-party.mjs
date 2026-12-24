#!/usr/bin/env node
// Lists the crates linked into the aioptim binary, with their licences, at the end of
// THIRD_PARTY_NOTICES.md: most licences ask for their text in every copy of the binary. Run from
// the workspace root after a dependency changes:
//
//   node tools/scripts/third-party.mjs            # rewrite the list
//   node tools/scripts/third-party.mjs --check    # fail when it is out of date (CI)
//
// Versions are left out, so an update that changes no licence changes nothing here. A crate under
// a choice of licences is used under MIT when that is one of them. A crate with a licence this
// script can't place stops it: read the licence, then add the crate to PICK.

import { execFileSync } from 'node:child_process';
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';

const FILE = 'THIRD_PARTY_NOTICES.md';
const HEADING = '## Crates in the binary';
// Those of release.yml.
const TARGETS = [
    'x86_64-unknown-linux-gnu',
    'aarch64-unknown-linux-gnu',
    'x86_64-apple-darwin',
    'aarch64-apple-darwin',
    'x86_64-pc-windows-msvc',
];
/** Read and accepted: the licence files that count for a crate that can't be used under MIT. */
const PICK = {
    blake3: ['LICENSE_CC0'],
    constant_time_eq: ['LICENSE-MIT0'],
    'error-code': ['LICENSE'],
    foldhash: ['LICENSE'],
    gethostname: ['LICENSE'],
    'option-ext': ['LICENSE.txt'],
    ring: ['LICENSE', 'LICENSE-BoringSSL', 'LICENSE-other-bits'],
    'rustls-webpki': ['LICENSE'],
    ryu: ['LICENSE-BOOST'],
    subtle: ['LICENSE'],
    untrusted: ['LICENSE.txt'],
    'webpki-roots': ['LICENSE'],
    'zlib-rs': ['LICENSE'],
    zstd: ['LICENSE'],
    'zstd-safe': ['LICENSE'],
    // The binding, and the C library it builds.
    'zstd-sys': ['LICENSE', 'zstd/LICENSE'],
};
/** Crates that ship no licence file: the crate whose file has the text their manifest names. */
const SAME_AS = { 'clipboard-win': 'error-code' };

function linkedCrates() {
    const args = TARGETS.flatMap((t) => ['--filter-platform', t]);
    const out = execFileSync(
        'cargo',
        ['metadata', '--format-version', '1', '--locked', ...args],
        { encoding: 'utf8', maxBuffer: 2 ** 28 },
    );
    const { packages, resolve } = JSON.parse(out);
    const byId = new Map(packages.map((p) => [p.id, p]));
    const nodes = new Map(resolve.nodes.map((n) => [n.id, n]));
    const linked = new Set();
    // Build scripts and procedural macros run while building; they are not in the binary.
    const visit = (id) => {
        const macro = byId
            .get(id)
            .targets.some((t) => t.kind.includes('proc-macro'));
        if (macro || linked.has(id)) return;
        linked.add(id);
        for (const dep of nodes.get(id).deps) {
            if (dep.dep_kinds.some((k) => k.kind === null)) visit(dep.pkg);
        }
    };
    visit(packages.find((p) => p.name === 'aioptim' && !p.source).id);
    return [...linked].map((id) => byId.get(id)).filter((p) => p.source);
}

const read = (crate, file) =>
    readFileSync(path.join(path.dirname(crate.manifest_path), file), 'utf8')
        .replace(/\r\n/g, '\n')
        .replace(/[ \t]+$/gm, '')
        .trim();

/** The copyright lines of the crate's MIT licence; its authors when it ships none. */
function mitHolders(crate) {
    const files = readdirSync(path.dirname(crate.manifest_path)).filter((f) =>
        /^(licen[sc]e|copying)/i.test(f),
    );
    const mit = files
        .sort((a, b) => /mit/i.test(b) - /mit/i.test(a))
        .map((f) => read(crate, f))
        .find((text) => text.includes('Permission is hereby granted, free'));
    const lines = mit?.match(
        /^\s*(?=.*(?:\(c\)|©|\d{4}))(?:copyright|©).*$/gim,
    );
    if (lines) return lines.map((l) => l.trim());
    const by = crate.authors.map((a) => a.replace(/\s*<.*>/, ''));
    return [`by ${by.join(', ') || `the ${crate.name} authors`}`];
}

/** Crates by name; the same text is written once. */
function section(crates) {
    const mit = new Map();
    const others = new Map();
    const seen = new Set();
    const add = (map, key, name) =>
        map.set(key, (map.get(key) ?? new Set()).add(name));
    const problems = [];
    for (const crate of crates) {
        const { name, license } = crate;
        const choice = !/\bAND\b/.test(license ?? '');
        if (choice && /\bMIT\b(?!-)/.test(license ?? '')) {
            add(mit, name, mitHolders(crate).join('; '));
            continue;
        }
        const like = SAME_AS[name];
        const source = like ? crates.find((c) => c.name === like) : crate;
        const files = PICK[like ?? name];
        if (!files || !source || source.license !== license) {
            problems.push(`${name} (${license})`);
            continue;
        }
        const link = crate.repository ?? `https://crates.io/crates/${name}`;
        if (seen.has(name)) continue;
        seen.add(name);
        for (const file of files) {
            add(others, read(source, file), `[${name}](${link}) (${license})`);
        }
    }
    if (problems.length) {
        console.error(
            `third-party: read the licence, then add to PICK:\n  ${problems.join('\n  ')}`,
        );
        process.exit(1);
    }
    const holders = [...mit].map(
        ([name, lines]) => `- ${name}: ${[...lines].join('; ')}`,
    );
    const texts = [...others].map(
        ([text, names]) =>
            `### ${[...names].map((n) => n.match(/^\[([^\]]+)/)[1]).join(', ')}\n\n` +
            `${[...names].map((n) => `- ${n}`).join('\n')}\n\n\`\`\`\`text\n${text}\n\`\`\`\``,
    );
    return `${HEADING}

Written by \`tools/scripts/third-party.mjs\`. The \`aioptim\` binary also has SQLite in it, which is in
the public domain.

### Under the MIT License

${holders.join('\n')}

\`\`\`text
${MIT}
\`\`\`

${texts.join('\n\n')}
`;
}

const notices = readFileSync(FILE, 'utf8');
/** The licence's text without its copyright line, as the notices above the list have it. */
const MIT = notices.match(
    /^Permission is hereby granted, free[\s\S]*?(?=\n```)/m,
)[0];

const crates = linkedCrates().sort((a, b) => (a.name < b.name ? -1 : 1));
const written = notices.split(`\n${HEADING}`)[0].trimEnd();
const next = `${written}\n\n${section(crates)}`;
if (process.argv.includes('--check')) {
    if (next !== notices) {
        console.error(
            `third-party: ${FILE} is out of date. Run node tools/scripts/third-party.mjs`,
        );
        process.exit(1);
    }
} else {
    writeFileSync(FILE, next);
    console.log(`✓ ${crates.length} crates listed in ${FILE}`);
}
