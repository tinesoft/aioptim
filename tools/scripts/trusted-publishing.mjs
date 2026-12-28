#!/usr/bin/env node
// Sets up trusted publishing (OIDC) from GitHub Actions to npm and crates.io, then deletes the
// publish tokens stored in the repository's secrets. Self-contained: copy this one file into any
// repository. It finds the repository and its packages itself, and is safe to run again.
//
//   node trusted-publishing.mjs --dry-run   # show what is done and what is missing
//   node trusted-publishing.mjs             # set it up, check it, delete the secrets
//   node trusted-publishing.mjs --lock      # after a release: make the packages refuse tokens
//   node trusted-publishing.mjs --help      # every option
//
// Needs Node 20+, `gh` signed in as an admin of the repository and, for npm packages, npm 11.15+
// signed in (`npm login`) to an account with two-factor authentication. Run it in a terminal: npm
// asks for the second factor, and crates.io for a token, which is never stored or printed.

import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync, realpathSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { createInterface } from 'node:readline';
import { Writable } from 'node:stream';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

const NPM = 'https://registry.npmjs.org';
const CRATES = 'https://crates.io';
const MIN_NPM = [11, 15];

const HELP = `Set up trusted publishing from GitHub Actions to npm and crates.io.

Usage: node trusted-publishing.mjs [options]

  --dry-run             show what is done and what is missing, change nothing
  --lock                make every package refuse ordinary tokens, once its latest version
                        was published through trusted publishing
  --workflow <file>     workflow that publishes (default: release.yml)
  --environment <name>  GitHub environment of the publish jobs (default: release)
  --branch <name>       only branch that may publish (default: the repository's default branch)
  --npm <a,b>           npm packages (default: the public package.json files in git, and their
                        optionalDependencies of the same scope); "" for none
  --crates <a,b>        crates (default: the publishable ones of the Cargo workspace); "" for none
  --secrets <a,b>       secrets to delete (default: NPM_TOKEN and CARGO_REGISTRY_TOKEN, for the
                        registries in use); "" for none
  --yes                 don't ask before changing anything
  --help                show this help

The workflow's publish jobs need "environment: <name>" and "permissions: id-token: write".
A package must exist before it can be set up: publish its first version by hand.`;

/** An expected problem: printed without a stack trace. */
class Stop extends Error {}

const list = (value) =>
    value
        .split(',')
        .map((item) => item.trim())
        .filter(Boolean);

function parse(argv) {
    const string = { type: 'string' };
    const boolean = { type: 'boolean', default: false };
    try {
        return parseArgs({
            args: argv,
            options: {
                'dry-run': boolean,
                lock: boolean,
                yes: boolean,
                help: boolean,
                workflow: { type: 'string', default: 'release.yml' },
                environment: { type: 'string', default: 'release' },
                branch: string,
                npm: string,
                crates: string,
                secrets: string,
            },
        }).values;
    } catch (error) {
        throw new Stop(`${error.message}\nSee --help.`);
    }
}

// ── The outside world, replaced in tests ────────────────────────────────────────────────────────

/** Runs a command. With `inherit`, the user sees it and can answer it. */
function runCommand(cmd, args, { cwd, input, inherit = false } = {}) {
    const result = spawnSync(cmd, args, {
        cwd,
        input,
        encoding: 'utf8',
        maxBuffer: 64 * 1024 * 1024,
        stdio: inherit
            ? 'inherit'
            : [input === undefined ? 'ignore' : 'pipe', 'pipe', 'pipe'],
        // npm is a .cmd file on Windows. Every argument it gets is checked by `valid`.
        shell: cmd === 'npm' && process.platform === 'win32',
    });
    if (result.error) throw new Stop(`${cmd}: ${result.error.message}`);
    return {
        status: result.status,
        stdout: result.stdout ?? '',
        stderr: result.stderr ?? '',
    };
}

/** Asks on the terminal; with `hidden`, nothing typed or pasted is shown. */
function askUser(question, { hidden = false } = {}) {
    if (!process.stdin.isTTY) {
        throw new Stop('this needs an answer: run it in a terminal.');
    }
    process.stdout.write(question);
    const silent = new Writable({ write: (_chunk, _enc, done) => done() });
    const input = createInterface({
        input: process.stdin,
        output: hidden ? silent : process.stdout,
        terminal: true,
    });
    return new Promise((resolve, reject) => {
        let answer;
        input.on('line', (line) => {
            answer = line.trim();
            input.close();
        });
        input.on('SIGINT', () => input.close());
        input.on('close', () => {
            if (hidden) process.stdout.write('\n');
            if (answer === undefined) reject(new Stop('cancelled.'));
            else resolve(answer);
        });
    });
}

const WORLD = {
    run: runCommand,
    ask: askUser,
    fetch: (...args) => fetch(...args),
    log: (line = '') => console.log(line),
    sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
    cwd: process.cwd(),
};

// ── What to set up ──────────────────────────────────────────────────────────────────────────────

/** stdout of a command that must succeed. */
function output(world, cmd, args, options) {
    const { status, stdout, stderr } = world.run(cmd, args, {
        cwd: world.cwd,
        ...options,
    });
    if (status !== 0) {
        throw new Stop(`${cmd} ${args.join(' ')} failed:\n${stderr.trim()}`);
    }
    return stdout;
}

/**
 * The public packages in git, and the optionalDependencies that share their scope: a prebuilt
 * binary has one such package per platform, often made at release time and so not in git.
 */
function findNpmPackages(world, root) {
    const files = output(world, 'git', ['ls-files', '-z', '*package.json'], {
        cwd: root,
    })
        .split('\0')
        .filter((file) => path.basename(file) === 'package.json')
        .filter((file) => !file.split('/').includes('node_modules'));
    const names = new Set();
    for (const file of files) {
        const pkg = JSON.parse(readFileSync(path.join(root, file), 'utf8'));
        if (pkg.private || !pkg.name || !pkg.version) continue;
        names.add(pkg.name);
        if (!pkg.name.startsWith('@')) continue;
        const scope = `${pkg.name.split('/')[0]}/`;
        for (const name of Object.keys(pkg.optionalDependencies ?? {})) {
            if (name.startsWith(scope)) names.add(name);
        }
    }
    return [...names].sort();
}

function findCrates(world, root) {
    if (!existsSync(path.join(root, 'Cargo.toml'))) return [];
    const metadata = JSON.parse(
        output(
            world,
            'cargo',
            ['metadata', '--no-deps', '--format-version', '1'],
            { cwd: root },
        ),
    );
    return metadata.packages
        .filter(({ publish }) => !publish || publish.includes('crates-io'))
        .map(({ name }) => name)
        .sort();
}

/** Names go into commands and URLs, so anything unexpected stops the script. */
function valid(kind, value, pattern) {
    if (!pattern.test(value)) throw new Stop(`not a valid ${kind}: ${value}`);
    return value;
}

function configure(world, options) {
    const root = output(world, 'git', ['rev-parse', '--show-toplevel']).trim();
    const repo = JSON.parse(
        output(world, 'gh', [
            'repo',
            'view',
            '--json',
            'nameWithOwner,defaultBranchRef',
        ]),
    );
    const npm =
        options.npm === undefined
            ? findNpmPackages(world, root)
            : list(options.npm);
    const crates =
        options.crates === undefined
            ? findCrates(world, root)
            : list(options.crates);
    if (npm.length + crates.length === 0) {
        throw new Stop('no package to publish found. See --npm and --crates.');
    }
    const secrets =
        options.secrets === undefined
            ? [
                  ...(npm.length ? ['NPM_TOKEN'] : []),
                  ...(crates.length ? ['CARGO_REGISTRY_TOKEN'] : []),
              ]
            : list(options.secrets);
    for (const name of npm) {
        valid('npm package', name, /^(@[\w.~-]+\/)?[\w.~][\w.~-]*$/);
    }
    for (const name of crates) valid('crate', name, /^[a-z][\w-]*$/i);
    for (const name of secrets) valid('secret', name, /^[a-z_]\w*$/i);
    return {
        root,
        repo: valid('repository', repo.nameWithOwner, /^[\w.-]+\/[\w.-]+$/),
        workflow: valid(
            'workflow file name',
            options.workflow,
            /^[\w.][\w.-]*\.ya?ml$/,
        ),
        environment: valid(
            'environment',
            options.environment,
            /^[\w.][\w.-]*$/,
        ),
        branch: valid(
            'branch',
            options.branch ?? repo.defaultBranchRef.name,
            /^[\w.][\w./-]*$/,
        ),
        npm,
        crates,
        secrets,
    };
}

/** A workflow without comments, so that a commented-out line counts for nothing. */
const readWorkflow = (file) =>
    readFileSync(file, 'utf8').replace(/(^|\s)#.*$/gm, '$1');

/** Trusted publishing fails at the next release unless the workflow asks for it. */
function checkWorkflow({ root, workflow, environment }) {
    const file = path.join(root, '.github/workflows', workflow);
    if (!existsSync(file)) {
        throw new Stop(`no .github/workflows/${workflow}. See --workflow.`);
    }
    const text = readWorkflow(file);
    const name = environment.replace(/[.]/g, '\\.');
    const missing = [];
    if (!/id-token:\s*['"]?write/.test(text)) {
        missing.push('permissions: id-token: write');
    }
    if (
        !new RegExp(
            `environment:\\s*(name:\\s*)?['"]?${name}['"]?\\s*$`,
            'm',
        ).test(text)
    ) {
        missing.push(`environment: ${environment}`);
    }
    if (missing.length) {
        throw new Stop(
            `the publish jobs of ${workflow} need:\n  ${missing.join('\n  ')}`,
        );
    }
}

/** The workflows that still read a secret. */
function usesOf(secret, { root }) {
    const dir = path.join(root, '.github/workflows');
    return readdirSync(dir)
        .filter((file) => /\.ya?ml$/.test(file))
        .filter((file) =>
            new RegExp(
                `secrets(\\.|\\[\\s*['"])${secret}(?![A-Za-z0-9_])`,
                'i',
            ).test(readWorkflow(path.join(dir, file))),
        );
}

// ── GitHub ──────────────────────────────────────────────────────────────────────────────────────

const same = (a, b) => (a ?? '').toLowerCase() === (b ?? '').toLowerCase();

/** {state: 'ok' | 'missing' | 'conflict', detail} of the environment. */
function readEnvironment(world, { repo, environment, branch }) {
    const url = `repos/${repo}/environments/${environment}`;
    const { status, stdout, stderr } = world.run('gh', ['api', url], {
        cwd: world.cwd,
    });
    if (status !== 0) {
        if (/HTTP 404/.test(stderr)) return { state: 'missing' };
        throw new Stop(`gh api ${url} failed:\n${stderr.trim()}`);
    }
    const found = JSON.parse(stdout);
    if (!found.deployment_branch_policy?.custom_branch_policies) {
        // GitHub makes a bare environment when a workflow first names it. Setting the branches of
        // one that has other rules (such as reviewers) would reset them.
        return found.deployment_branch_policy || found.protection_rules?.length
            ? { state: 'conflict', detail: 'it has other protection rules' }
            : { state: 'missing' };
    }
    const policies = JSON.parse(
        output(world, 'gh', ['api', `${url}/deployment-branch-policies`]),
    ).branch_policies;
    if (policies.length === 0) return { state: 'missing', restricted: true };
    const [only] = policies;
    return policies.length === 1 &&
        only.name === branch &&
        (only.type ?? 'branch') === 'branch'
        ? { state: 'ok' }
        : {
              state: 'conflict',
              detail: `it allows ${policies.map(({ name }) => name).join(', ')}`,
          };
}

function createEnvironment(
    world,
    { repo, environment, branch },
    { restricted },
) {
    const url = `repos/${repo}/environments/${environment}`;
    if (!restricted) {
        output(world, 'gh', ['api', '-X', 'PUT', url, '--input', '-'], {
            input: JSON.stringify({
                deployment_branch_policy: {
                    protected_branches: false,
                    custom_branch_policies: true,
                },
            }),
        });
    }
    output(world, 'gh', [
        ...['api', '-X', 'POST', `${url}/deployment-branch-policies`],
        ...['-f', `name=${branch}`, '-f', 'type=branch'],
    ]);
}

function deleteSecrets(world, config) {
    const stored = JSON.parse(
        output(world, 'gh', [
            ...['secret', 'list', '-R', config.repo, '--json', 'name'],
        ]),
    ).map(({ name }) => name);
    let kept = 0;
    for (const name of config.secrets) {
        const uses = usesOf(name, config);
        if (!stored.includes(name)) {
            world.log(`  ✓ secret ${name}: not stored`);
        } else if (uses.length) {
            kept += 1;
            world.log(`  ! secret ${name}: kept, ${uses.join(', ')} uses it`);
        } else {
            output(world, 'gh', ['secret', 'delete', name, '-R', config.repo]);
            world.log(`  ✓ secret ${name}: deleted`);
        }
    }
    return kept;
}

// ── npm ─────────────────────────────────────────────────────────────────────────────────────────

// Outside the repository, so that npm doesn't mix in its package.json.
const NPM_CWD = { cwd: tmpdir() };
const REGISTRY = ['--registry', `${NPM}/`];

function checkNpmLogin(world) {
    const version = output(world, 'npm', ['--version'], NPM_CWD).trim();
    const [major, minor] = version.split('.').map(Number);
    if (major < MIN_NPM[0] || (major === MIN_NPM[0] && minor < MIN_NPM[1])) {
        throw new Stop(
            `npm ${version} is too old: npm install -g npm@^${MIN_NPM.join('.')}.0`,
        );
    }
    if (world.run('npm', ['whoami', ...REGISTRY], NPM_CWD).status !== 0) {
        throw new Stop('not signed in to npm: run `npm login` first.');
    }
}

/** npm asks for the second factor only when its output is a terminal, so not while it is read. */
function readTrust(world, name) {
    const args = ['trust', 'list', name, ...REGISTRY];
    const read = () => world.run('npm', [...args, '--json'], NPM_CWD);
    let result = read();
    if (result.status !== 0 && /EOTP|one-time pass/i.test(result.stderr)) {
        world.log(
            '\nnpm asks for your second factor. On its page, tick "skip two-factor authentication\nfor the next 5 minutes", or it asks again for every package.\n',
        );
        world.run('npm', args, { ...NPM_CWD, inherit: true });
        result = read();
    }
    if (result.status !== 0) {
        // npm hides the registry's reason, which is most often the account's second factor.
        const hint = /E403/.test(result.stderr)
            ? `\n\nnpm refuses this to an account without two-factor authentication, or that can't write the
package. Turn it on at https://www.npmjs.com/settings/~/profile, then run \`npm login\` again.`
            : '';
        // pnpm passes its own settings on to npm, which warns about each of them.
        const reason = result.stderr.replace(/^npm warn Unknown .*\n/gm, '');
        throw new Stop(
            `npm can't read the trusted publisher of ${name}:\n${reason.trim()}${hint}`,
        );
    }
    // One JSON object after another, or nothing.
    return result.stdout
        .trim()
        .split(/\n\s*(?=\{)/)
        .filter(Boolean)
        .map((json) => JSON.parse(json));
}

function readNpm(world, name, { repo, workflow, environment }) {
    const publishers = readTrust(world, name);
    if (publishers.length === 0) return { state: 'missing' };
    const matches = (it) =>
        it.type === 'github' &&
        same(it.repository, repo) &&
        it.file === workflow &&
        it.environment === environment &&
        (it.permissions ?? []).includes('createPackage');
    return publishers.every(matches)
        ? { state: 'ok' }
        : {
              state: 'conflict',
              detail: `${JSON.stringify(publishers)}\n    To replace it: npm trust revoke ${name} --id <id>`,
          };
}

function trustOnNpm(world, name, { repo, workflow, environment }) {
    const { status } = world.run(
        'npm',
        [
            ...['trust', 'github', name, '--file', workflow],
            ...['--repository', repo, '--environment', environment],
            ...['--allow-publish', '--yes', ...REGISTRY],
        ],
        { ...NPM_CWD, inherit: true },
    );
    if (status !== 0) throw new Stop(`npm could not set up ${name}.`);
}

/** The latest version of a package, and whether a trusted publisher published it. */
async function latestOnNpm(world, name) {
    const response = await world.fetch(
        `${NPM}/${name.replace('/', '%2f')}/latest`,
    );
    if (response.status === 404) return null;
    if (!response.ok) {
        throw new Stop(`npm answered ${response.status} for ${name}.`);
    }
    const { version, _npmUser } = await response.json();
    return { version, trusted: Boolean(_npmUser?.trustedPublisher) };
}

// ── crates.io ───────────────────────────────────────────────────────────────────────────────────

async function crates(world, method, url, { token, body, optional } = {}) {
    const response = await world.fetch(`${CRATES}/api/v1/${url}`, {
        method,
        headers: {
            // crates.io refuses a request without one.
            'User-Agent': 'trusted-publishing-setup',
            ...(token && { Authorization: token }),
            ...(body && { 'Content-Type': 'application/json' }),
        },
        body: body && JSON.stringify(body),
    });
    if (optional && response.status === 404) return null;
    const text = await response.text();
    if (!response.ok) {
        let detail = text.slice(0, 300);
        try {
            detail = JSON.parse(text)
                .errors.map((e) => e.detail)
                .join('; ');
        } catch {
            // Not crates.io's usual JSON: show what came.
        }
        throw new Stop(
            `crates.io answered ${response.status} to ${method} ${url}: ${detail}`,
        );
    }
    return JSON.parse(text);
}

async function askCratesToken(world, names) {
    world.log(`
crates.io needs a token to change these settings. Make one that expires soon:
  ${CRATES}/settings/tokens/new
  Endpoint scopes: trusted-publishing
  Crate scopes:    ${names.join(', ')}`);
    const token = await world.ask('Token (hidden): ', { hidden: true });
    if (!/^[\x21-\x7e]+$/.test(token)) throw new Stop('that is not a token.');
    return token;
}

async function readCrate(world, name, config, token) {
    const { github_configs: publishers } = await crates(
        world,
        'GET',
        `trusted_publishing/github_configs?crate=${name}`,
        { token },
    );
    if (publishers.length === 0) return { state: 'missing' };
    const matches = (it) =>
        same(`${it.repository_owner}/${it.repository_name}`, config.repo) &&
        it.workflow_filename === config.workflow &&
        it.environment === config.environment;
    return publishers.every(matches)
        ? { state: 'ok' }
        : {
              state: 'conflict',
              detail: `${publishers
                  .map(
                      (it) =>
                          `${it.repository_owner}/${it.repository_name}, ${it.workflow_filename}, environment ${it.environment}`,
                  )
                  .join(
                      '; ',
                  )}\n    To remove it: ${CRATES}/crates/${name}/settings`,
          };
}

async function trustOnCrates(world, name, config, token) {
    const [owner, repository] = config.repo.split('/');
    await crates(world, 'POST', 'trusted_publishing/github_configs', {
        token,
        body: {
            github_config: {
                crate: name,
                repository_owner: owner,
                repository_name: repository,
                workflow_filename: config.workflow,
                environment: config.environment,
            },
        },
    });
}

async function latestOnCrates(world, name) {
    const found = await crates(world, 'GET', `crates/${name}`, {
        optional: true,
    });
    if (!found) return null;
    const version = found.crate.newest_version;
    const latest = found.versions.find(({ num }) => num === version);
    return {
        version,
        trusted: Boolean(latest?.trustpub_data),
        locked: found.crate.trustpub_only,
    };
}

// ── The commands ────────────────────────────────────────────────────────────────────────────────

/** Every package with its latest version. Stops when one was never published. */
async function readLatest(world, config) {
    const packages = [];
    for (const name of config.npm) {
        const latest = await latestOnNpm(world, name);
        packages.push({ registry: 'npm', name, latest });
    }
    for (const name of config.crates) {
        const latest = await latestOnCrates(world, name);
        packages.push({ registry: 'crates.io', name, latest });
    }
    const unpublished = packages.filter(({ latest }) => !latest);
    if (unpublished.length) {
        throw new Stop(
            `publish the first version of these by hand, or leave them out with --npm or --crates:\n${unpublished
                .map(({ registry, name }) => `  ${name} (${registry})`)
                .join('\n')}`,
        );
    }
    return packages;
}

/** Reads and prints the state of the environment and of every package. */
async function readAll(world, config, token) {
    const items = [
        {
            label: `GitHub environment ${config.environment}`,
            ...readEnvironment(world, config),
            create: (item) => createEnvironment(world, config, item),
        },
    ];
    for (const name of config.npm) {
        items.push({
            label: `npm ${name}`,
            ...readNpm(world, name, config),
            create: async () => {
                trustOnNpm(world, name, config);
                await world.sleep(2000); // npm's advice, for its rate limit
            },
        });
    }
    for (const name of config.crates) {
        items.push({
            label: `crates.io ${name}`,
            ...(await readCrate(world, name, config, token)),
            create: () => trustOnCrates(world, name, config, token),
        });
    }
    const marks = { ok: '✓', missing: '·', conflict: '✗' };
    const words = { ok: 'set up', missing: 'to set up', conflict: 'differs' };
    world.log();
    for (const { label, state, detail } of items) {
        world.log(
            `  ${marks[state]} ${label}: ${words[state]}${detail ? `: ${detail}` : ''}`,
        );
    }
    world.log();
    return items;
}

async function confirm(world, options, question) {
    if (options.yes) return;
    const answer = await world.ask(`${question} [y/N] `);
    if (!/^y(es)?$/i.test(answer)) throw new Stop('cancelled.');
}

async function setUp(world, config, options) {
    checkWorkflow(config);
    await readLatest(world, config);
    if (config.npm.length) {
        checkNpmLogin(world);
        readTrust(world, config.npm[0]); // fails here, before a token is asked for
    }
    const token = config.crates.length
        ? await askCratesToken(world, config.crates)
        : undefined;

    const before = await readAll(world, config, token);
    if (before.some(({ state }) => state === 'conflict')) {
        throw new Stop(
            'something else is set up already (✗). Nothing was changed.',
        );
    }
    const missing = before.filter(({ state }) => state === 'missing');
    if (options['dry-run']) {
        for (const name of config.secrets) {
            const uses = usesOf(name, config);
            world.log(
                uses.length
                    ? `  Would keep the secret ${name}: ${uses.join(', ')} uses it.`
                    : `  Would delete the secret ${name}, if it is stored.`,
            );
        }
        world.log('Dry run: nothing was changed.');
        return 0;
    }
    await confirm(
        world,
        options,
        `Set up ${missing.length} and then delete ${config.secrets.join(', ') || 'no secret'}?`,
    );
    for (const item of missing) await item.create(item);

    if (missing.length) {
        const after = await readAll(world, config, token);
        if (after.some(({ state }) => state !== 'ok')) {
            throw new Stop('not everything is set up: no secret was deleted.');
        }
    }
    const kept = deleteSecrets(world, config);
    world.log(`
Left for you, as deleting a secret doesn't disable its token:`);
    if (config.npm.length) {
        world.log(
            '  Revoke the old npm token: https://www.npmjs.com/settings/~/tokens',
        );
    }
    if (config.crates.length) {
        world.log(
            `  Revoke the old crates.io token, and the one used here: ${CRATES}/settings/tokens`,
        );
    }
    world.log('  After the next release, run this again with --lock.');
    return kept ? 1 : 0;
}

async function lock(world, config, options) {
    const packages = await readLatest(world, config);
    world.log();
    for (const { registry, name, latest } of packages) {
        world.log(
            `  ${latest.trusted ? '✓' : '✗'} ${registry} ${name} ${latest.version}: ${latest.trusted ? '' : 'not '}published through trusted publishing`,
        );
    }
    world.log();
    if (packages.some(({ latest }) => !latest.trusted)) {
        throw new Stop(
            'make a release through trusted publishing first. Nothing was changed.',
        );
    }
    if (options['dry-run']) {
        world.log('Dry run: nothing was changed.');
        return 0;
    }
    if (config.npm.length) checkNpmLogin(world);
    const open = packages.filter(
        ({ registry, latest }) => registry === 'crates.io' && !latest.locked,
    );
    const token = open.length
        ? await askCratesToken(
              world,
              open.map(({ name }) => name),
          )
        : undefined;
    await confirm(
        world,
        options,
        `Make these ${packages.length} packages refuse tokens?`,
    );
    for (const name of config.npm) {
        const { status } = world.run(
            'npm',
            ['access', 'set', 'mfa=publish', name, ...REGISTRY],
            { ...NPM_CWD, inherit: true },
        );
        if (status !== 0) throw new Stop(`npm could not lock ${name}.`);
        world.log(`  ✓ npm ${name}: refuses tokens`);
    }
    for (const { name } of open) {
        await crates(world, 'PATCH', `crates/${name}`, {
            token,
            body: { crate: { trustpub_only: true } },
        });
        world.log(`  ✓ crates.io ${name}: trusted publishing only`);
    }
    if (open.length) {
        world.log(`\nRevoke the token used here: ${CRATES}/settings/tokens`);
    }
    return 0;
}

/** Runs the script and returns its exit code. */
export async function main(argv, overrides = {}) {
    const world = { ...WORLD, ...overrides };
    try {
        const options = parse(argv);
        if (options.help) {
            world.log(HELP);
            return 0;
        }
        const config = configure(world, options);
        world.log(`Repository:  ${config.repo}
Workflow:    ${config.workflow}
Environment: ${config.environment}, only from the branch ${config.branch}
npm:         ${config.npm.join(', ') || 'none'}
crates.io:   ${config.crates.join(', ') || 'none'}
Secrets:     ${config.secrets.join(', ') || 'none'}`);
        return await (options.lock ? lock : setUp)(world, config, options);
    } catch (error) {
        if (!(error instanceof Stop)) throw error;
        world.log(`trusted-publishing: ${error.message}`);
        return 1;
    }
}

if (
    process.argv[1] &&
    realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)
) {
    process.exitCode = await main(process.argv.slice(2));
}
