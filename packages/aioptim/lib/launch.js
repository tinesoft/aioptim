'use strict';

// Launcher for the npm bin of aioptim (@aioptim/cli's only bin, so `npx` knows what to run):
// resolves the prebuilt binary from this platform's @aioptim/* package and runs it. The binary's
// crate has the same name, so `cargo install aioptim` builds it from source.

const { spawnSync } = require('node:child_process');

const PLATFORM_PACKAGES = {
    'darwin-arm64': '@aioptim/darwin-arm64',
    'darwin-x64': '@aioptim/darwin-x64',
    'linux-x64': '@aioptim/linux-x64-gnu',
    'linux-arm64': '@aioptim/linux-arm64-gnu',
    'win32-x64': '@aioptim/win32-x64-msvc',
};

function launch(name) {
    const key = `${process.platform}-${process.arch}`;
    const pkgName = PLATFORM_PACKAGES[key];

    if (!pkgName) {
        console.error(`${name}: no prebuilt binary for ${key}.`);
        console.error(`Install from source instead: cargo install ${name}`);
        process.exit(1);
    }

    let binPath;
    try {
        const pkgJsonPath = require.resolve(`${pkgName}/package.json`);
        const pkgDir = pkgJsonPath.slice(0, -'package.json'.length);
        const binName = process.platform === 'win32' ? `${name}.exe` : name;
        binPath = `${pkgDir}bin/${binName}`;
    } catch {
        console.error(
            `${name}: platform package "${pkgName}" is not installed.`,
        );
        console.error(`Install from source instead: cargo install ${name}`);
        process.exit(1);
    }

    const result = spawnSync(binPath, process.argv.slice(2), {
        stdio: 'inherit',
    });

    if (result.error) {
        console.error(
            `${name}: failed to launch binary — ${result.error.message}`,
        );
        process.exit(1);
    }

    process.exit(result.status ?? 1);
}

module.exports = { launch };
