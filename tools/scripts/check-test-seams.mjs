// Fails when a source file under crates/*/src holds a #[cfg(test)] module. Tests drive aioptim
// through its seams (CONTRIBUTING.md, Testing), from crates/*/tests.
//
// LEGACY maps a file that may still hold tests to how many. It is empty, and should stay so.
import { readFileSync, readdirSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const LEGACY = new Map();

/** Problems found, given each source file's text and the LEGACY counts. Empty when the tree passes. */
export function check(sources, legacy = LEGACY) {
    const problems = [];
    for (const [file, text] of sources) {
        const tests = (text.match(/#\[test\]/g) ?? []).length;
        const allowed = legacy.get(file);
        if (allowed === undefined) {
            if (/#\[cfg\(test\)\]/.test(text)) {
                problems.push(
                    `${file}: tests go through a seam under crates/*/tests (CONTRIBUTING.md, ` +
                        'Testing), not a #[cfg(test)] module',
                );
            }
        } else if (tests > allowed) {
            problems.push(
                `${file}: holds ${tests} #[test]s, LEGACY allows ${allowed}. New tests go through a ` +
                    'seam under crates/*/tests (CONTRIBUTING.md, Testing)',
            );
        } else if (tests < allowed) {
            problems.push(
                tests === 0
                    ? `${file}: holds no #[test] any more: take it off LEGACY in ` +
                          'tools/scripts/check-test-seams.mjs'
                    : `${file}: holds ${tests} #[test]s: lower its LEGACY count from ${allowed} ` +
                          `to ${tests} in tools/scripts/check-test-seams.mjs`,
            );
        }
    }
    const seen = new Set(sources.keys());
    for (const file of legacy.keys()) {
        if (!seen.has(file))
            problems.push(
                `${file}: gone: take it off LEGACY in tools/scripts/check-test-seams.mjs`,
            );
    }
    return problems;
}

function rustFiles(dir) {
    return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
        const p = path.posix.join(dir, e.name);
        if (e.isDirectory()) return rustFiles(p);
        return e.name.endsWith('.rs') ? [p] : [];
    });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
    const sources = readdirSync('crates', { withFileTypes: true })
        .filter((e) => e.isDirectory())
        .flatMap((e) => {
            const src = path.posix.join('crates', e.name, 'src');
            try {
                return rustFiles(src);
            } catch {
                return [];
            }
        });
    const problems = check(
        new Map(sources.map((f) => [f, readFileSync(f, 'utf8')])),
    );
    if (problems.length) {
        console.error(problems.join('\n'));
        process.exit(1);
    }
}
