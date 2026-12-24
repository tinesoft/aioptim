#!/usr/bin/env node
// Publishes aioptim's npm packages: one per-platform package per release
// build-matrix target, built from the binary archives already uploaded as
// CI artifacts, plus the launcher package `@aioptim/cli` (packages/aioptim), all at the release
// version. A package already on npm at that version is skipped, so a
// failed publish can be rerun. Run from the workspace root with RELEASE_TAG and
// (optionally) ARTIFACTS_DIR set — see the npm-publish job in
// .github/workflows/release.yml.
//
// With PACK_DIR set, it packs each package into PACK_DIR instead of publishing it, and
// skips the platforms that have no archive: tools/scripts/npm-smoke.mjs uses this.

import { execFileSync } from 'node:child_process';
import {
    cpSync,
    mkdirSync,
    mkdtempSync,
    readFileSync,
    readdirSync,
    writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

const RELEASE_TAG = process.env.RELEASE_TAG ?? '';
const VERSION = RELEASE_TAG.replace(/^v/, '');
const ARTIFACTS_DIR = process.env.ARTIFACTS_DIR ?? 'dist/artifacts';
const PACK_DIR = process.env.PACK_DIR;

// Shipped in every package: aioptim's licence and the notices of the code it copies.
const LEGAL = ['LICENSE', 'THIRD_PARTY_NOTICES.md'];

// Every platform package carries the executable, and the launcher package runs it.
const BINARIES = ['aioptim'];
const LAUNCHERS = ['packages/aioptim'];

if (!VERSION) {
    console.error(
        'npm-publish: RELEASE_TAG env var is required (e.g. "v0.2.0")',
    );
    process.exit(1);
}

const PLATFORMS = [
    {
        name: '@aioptim/darwin-arm64',
        os: 'darwin',
        cpu: 'arm64',
        target: 'aarch64-apple-darwin',
    },
    {
        name: '@aioptim/darwin-x64',
        os: 'darwin',
        cpu: 'x64',
        target: 'x86_64-apple-darwin',
    },
    {
        name: '@aioptim/linux-x64-gnu',
        os: 'linux',
        cpu: 'x64',
        target: 'x86_64-unknown-linux-gnu',
    },
    {
        name: '@aioptim/linux-arm64-gnu',
        os: 'linux',
        cpu: 'arm64',
        target: 'aarch64-unknown-linux-gnu',
    },
    {
        name: '@aioptim/win32-x64-msvc',
        os: 'win32',
        cpu: 'x64',
        target: 'x86_64-pc-windows-msvc',
    },
];

function findArchive(target) {
    const prefix = `aioptim-v${VERSION}-${target}`;
    // The Windows target also produces an MSI installer under this same
    // prefix (aioptim-v<version>-x86_64-pc-windows-msvc.msi) — match the
    // binary archive's extension exactly so that never gets picked instead.
    const match = readdirSync(ARTIFACTS_DIR).find(
        (f) =>
            f.startsWith(prefix) &&
            (f.endsWith('.tar.gz') || f.endsWith('.zip')),
    );
    if (!match) {
        if (PACK_DIR) return null;
        throw new Error(
            `no build artifact found for ${target} (expected ${prefix}.{tar.gz,zip} in ${ARTIFACTS_DIR})`,
        );
    }
    return path.join(ARTIFACTS_DIR, match);
}

function extract(archivePath, destDir) {
    mkdirSync(destDir, { recursive: true });
    if (archivePath.endsWith('.zip')) {
        execFileSync('unzip', ['-q', archivePath, '-d', destDir]);
    } else {
        execFileSync('tar', ['xzf', archivePath, '-C', destDir]);
    }
    // Both archive layouts stage a single `aioptim-v<version>-<target>/` dir.
    const [staged] = readdirSync(destDir);
    return path.join(destDir, staged);
}

function publishPlatformPackage(platform) {
    const archive = findArchive(platform.target);
    if (!archive) {
        console.log(`» no archive for ${platform.target}, not packed`);
        return;
    }
    // The scoped name's `/` would make mkdtemp look for a missing
    // `@aioptim/` parent dir, so flatten it for the temp-dir prefix.
    const work = mkdtempSync(
        path.join(tmpdir(), `${platform.name.replace(/[@/]/g, '_')}-`),
    );
    const staged = extract(archive, work);

    const pkgDir = path.join(work, 'pkg');
    const binDir = path.join(pkgDir, 'bin');
    mkdirSync(binDir, { recursive: true });

    // The executable, launched by @aioptim/cli's bin/aioptim.js.
    const exe = platform.os === 'win32' ? '.exe' : '';
    for (const binary of BINARIES) {
        cpSync(
            path.join(staged, `${binary}${exe}`),
            path.join(binDir, `${binary}${exe}`),
        );
    }
    // The binaries carry the redaction regexes, so the notices travel with them.
    for (const doc of LEGAL) {
        cpSync(path.join(staged, doc), path.join(pkgDir, doc));
    }

    writeFileSync(
        path.join(pkgDir, 'package.json'),
        JSON.stringify(
            {
                name: platform.name,
                version: VERSION,
                description: `aioptim prebuilt binary for ${platform.os}/${platform.cpu}`,
                license: 'MIT',
                // npm provenance and trusted publishing (OIDC) reject a
                // publish whose repository.url doesn't match the GitHub repo.
                repository: {
                    type: 'git',
                    url: 'git+https://github.com/tinesoft/aioptim.git',
                },
                os: [platform.os],
                cpu: [platform.cpu],
                files: ['bin', ...LEGAL],
                // Scoped packages default to private on npm; this must be
                // public so `npm install @aioptim/cli` can resolve it.
                publishConfig: { access: 'public' },
            },
            null,
            2,
        ) + '\n',
    );

    publish(platform.name, pkgDir);
}

/**
 * Publishes the launcher package in `dir`. Only what it ships (its `files`) is copied: the
 * source dir also holds a pnpm node_modules and tests.
 */
function publishLauncherPackage(dir) {
    const pkgJson = JSON.parse(
        readFileSync(path.join(dir, 'package.json'), 'utf8'),
    );
    const work = mkdtempSync(
        path.join(tmpdir(), `${pkgJson.name.replace(/[@/]/g, '_')}-`),
    );
    for (const entry of pkgJson.files) {
        if (!LEGAL.includes(entry)) {
            cpSync(path.join(dir, entry), path.join(work, entry), {
                recursive: true,
            });
        }
    }
    for (const doc of LEGAL) {
        cpSync(doc, path.join(work, doc));
    }
    writeFileSync(path.join(work, 'README.md'), npmReadme());

    pkgJson.version = VERSION;
    for (const platform of PLATFORMS) {
        pkgJson.optionalDependencies[platform.name] = VERSION;
    }
    // The tools that develop and test the launcher, never needed by those who install it.
    delete pkgJson.devDependencies;
    writeFileSync(
        path.join(work, 'package.json'),
        JSON.stringify(pkgJson, null, 2) + '\n',
    );

    publish(pkgJson.name, work);
}

/**
 * The repo's README for the npm page. npm can't serve the repo's files, so its relative
 * links point at GitHub at the release tag: images at their raw files, other files at
 * their GitHub page.
 */
function npmReadme() {
    const repo = 'https://github.com/tinesoft/aioptim';
    const raw = `https://raw.githubusercontent.com/tinesoft/aioptim/${RELEASE_TAG}/`;
    const blob = `${repo}/blob/${RELEASE_TAG}/`;
    return readFileSync('README.md', 'utf8').replace(
        /(\]\(|src="|srcset=")(?!https?:|#|mailto:)([^)"\s]+)/g,
        (_, lead, target) =>
            lead + (target.startsWith('assets/') ? raw : blob) + target,
    );
}

/** Whether `name@VERSION` is already on npm (npm refuses to publish over it). */
function isPublished(name) {
    try {
        const out = execFileSync(
            'npm',
            ['view', `${name}@${VERSION}`, 'version'],
            {
                stdio: ['ignore', 'pipe', 'ignore'],
            },
        );
        return out.toString().trim() === VERSION;
    } catch {
        return false; // E404: the package does not exist yet
    }
}

function publish(name, dir) {
    if (PACK_DIR) {
        console.log(`» packing ${name}@${VERSION}`);
        execFileSync(
            'npm',
            ['pack', dir, '--pack-destination', PACK_DIR, '--silent'],
            { stdio: ['ignore', 'ignore', 'inherit'] },
        );
        return;
    }
    if (isPublished(name)) {
        console.log(`» ${name}@${VERSION} is already on npm, skipping`);
        return;
    }
    console.log(`» publishing ${name}@${VERSION}`);
    execFileSync(
        'npm',
        ['publish', dir, '--provenance', '--access', 'public'],
        {
            stdio: 'inherit',
        },
    );
}

for (const platform of PLATFORMS) {
    publishPlatformPackage(platform);
}
for (const dir of LAUNCHERS) {
    publishLauncherPackage(dir);
}
