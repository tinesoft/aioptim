import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { main } from './trusted-publishing.mjs';

const WORKFLOW = `
jobs:
  publish:
    environment: release
    permissions:
      id-token: write
`;
const TOKEN = 'cio-very-secret';

/** A repository with two npm packages and a crate, and registries and a GitHub that hold state. */
function fake(t, { workflow = WORKFLOW, ...initial } = {}) {
    const root = mkdtempSync(path.join(tmpdir(), 'trusted-publishing-'));
    t.after(() => rmSync(root, { recursive: true, force: true }));
    const write = (file, text) => {
        mkdirSync(path.dirname(path.join(root, file)), { recursive: true });
        writeFileSync(path.join(root, file), text);
    };
    write('.github/workflows/release.yml', workflow);
    write('Cargo.toml', '');
    write('package.json', '{"name":"root","version":"1.0.0","private":true}');
    write(
        'cli/package.json',
        JSON.stringify({
            name: '@acme/cli',
            version: '1.0.0',
            optionalDependencies: { '@acme/linux': '1.0.0', fsevents: '2' },
        }),
    );

    const state = {
        environment: null,
        branches: [],
        npm: {},
        crates: [],
        secrets: ['NPM_TOKEN', 'CARGO_REGISTRY_TOKEN', 'OTHER'],
        published: ['@acme/cli', '@acme/linux', 'acme'],
        trusted: false,
        needsOtp: false,
        dropWrites: false,
        npmVersion: '11.19.0',
        ...initial,
    };
    const changes = [];
    const lines = [];
    const ok = (value = '') => ({
        status: 0,
        stdout: typeof value === 'string' ? value : JSON.stringify(value),
        stderr: '',
    });
    const failed = (stderr) => ({ status: 1, stdout: '', stderr });
    const after = (args, flag) => args[args.indexOf(flag) + 1];

    function gh(args, input) {
        const line = args.join(' ');
        if (line.startsWith('repo view')) {
            return ok({
                nameWithOwner: 'acme/tool',
                defaultBranchRef: { name: 'main' },
            });
        }
        if (line.startsWith('secret list')) {
            return ok(state.secrets.map((name) => ({ name })));
        }
        if (line.startsWith('secret delete')) {
            changes.push(`delete ${args[2]}`);
            state.secrets = state.secrets.filter((name) => name !== args[2]);
            return ok();
        }
        if (args.includes('PUT')) {
            changes.push('environment');
            state.environment = {
                ...JSON.parse(input),
                protection_rules: [{ type: 'branch_policy' }],
            };
            return ok();
        }
        if (args.includes('POST')) {
            changes.push(`branch ${after(args, '-f')}`);
            state.branches.push({ name: after(args, '-f').slice(5) });
            return ok();
        }
        if (line.endsWith('deployment-branch-policies')) {
            return ok({ branch_policies: state.branches });
        }
        return state.environment
            ? ok(state.environment)
            : failed('gh: Not Found (HTTP 404)');
    }

    function npm(args, { inherit }) {
        if (args[0] === '--version') return ok(state.npmVersion);
        if (args[0] === 'whoami') return ok('someone');
        if (args[0] === 'access') {
            changes.push(`lock ${args[3]}`);
            return ok();
        }
        const name = args[2];
        if (args[1] === 'list') {
            if (state.forbidden) {
                return failed(
                    'npm warn Unknown env config "x".\nnpm error code E403',
                );
            }
            if (inherit) state.needsOtp = false;
            if (state.needsOtp) return failed('npm error code EOTP');
            return ok(state.npm[name] ?? '');
        }
        changes.push(`npm ${name}`);
        if (!state.dropWrites) {
            state.npm[name] = {
                id: '1',
                type: 'github',
                file: after(args, '--file'),
                repository: after(args, '--repository'),
                environment: after(args, '--environment'),
                permissions: ['createPackage'],
            };
        }
        return ok();
    }

    const respond = (status, body) => ({
        ok: status < 400,
        status,
        json: async () => body,
        text: async () => JSON.stringify(body),
    });
    async function fetch(url, { method = 'GET', body, headers } = {}) {
        if (url.startsWith('https://registry.npmjs.org/')) {
            const name = decodeURIComponent(url.split('/')[3]);
            return state.published.includes(name)
                ? respond(200, {
                      version: '1.0.0',
                      _npmUser: state.trusted ? { trustedPublisher: {} } : {},
                  })
                : respond(404, {});
        }
        assert.ok(url.startsWith('https://crates.io/api/v1/'), url);
        if (url.includes('trusted_publishing') || method === 'PATCH') {
            assert.equal(headers.Authorization, TOKEN);
        } else {
            assert.equal(headers.Authorization, undefined);
        }
        if (method === 'POST') {
            const { github_config: config } = JSON.parse(body);
            changes.push(`crate ${config.crate}`);
            state.crates.push(config);
            return respond(200, { github_config: config });
        }
        if (method === 'PATCH') {
            assert.deepEqual(JSON.parse(body), {
                crate: { trustpub_only: true },
            });
            changes.push(`lock ${url.split('/').at(-1)}`);
            return respond(200, {});
        }
        if (url.includes('trusted_publishing')) {
            return respond(200, { github_configs: state.crates });
        }
        return state.published.includes(url.split('/').at(-1))
            ? respond(200, {
                  crate: { newest_version: '1.0.0', trustpub_only: false },
                  versions: [
                      {
                          num: '1.0.0',
                          trustpub_data: state.trusted ? {} : null,
                      },
                  ],
              })
            : respond(404, {});
    }

    const world = {
        cwd: root,
        fetch,
        sleep: async () => {},
        log: (line = '') => lines.push(line),
        ask: async (_question, { hidden } = {}) => (hidden ? TOKEN : 'y'),
        run(cmd, args, options = {}) {
            if (cmd === 'gh') return gh(args, options.input);
            if (cmd === 'npm') return npm(args, options);
            if (cmd === 'cargo') {
                return ok({
                    packages: [
                        { name: 'acme', publish: null },
                        { name: 'xtask', publish: [] },
                    ],
                });
            }
            return args[0] === 'rev-parse'
                ? ok(root)
                : ok('package.json\0cli/package.json\0');
        },
    };
    return {
        state,
        changes,
        run: (...argv) => main(argv, world),
        text: () => lines.join('\n'),
    };
}

const SET_UP = [
    'environment',
    'branch name=main',
    'npm @acme/cli',
    'npm @acme/linux',
    'crate acme',
];

test('sets up every package it finds, then deletes the secrets', async (t) => {
    const it = fake(t);
    assert.equal(await it.run(), 0, it.text());
    assert.deepEqual(it.changes, [
        ...SET_UP,
        'delete NPM_TOKEN',
        'delete CARGO_REGISTRY_TOKEN',
    ]);
    assert.deepEqual(it.state.secrets, ['OTHER']);
    assert.ok(!it.text().includes(TOKEN));

    // A second run finds nothing to do.
    it.changes.length = 0;
    assert.equal(await it.run(), 0, it.text());
    assert.deepEqual(it.changes, []);
});

test('a dry run changes nothing', async (t) => {
    const it = fake(t, { trusted: true });
    assert.equal(await it.run('--dry-run'), 0, it.text());
    assert.equal(await it.run('--lock', '--dry-run'), 0, it.text());
    assert.deepEqual(it.changes, []);
});

test('options choose the branch, the packages and the secrets', async (t) => {
    const it = fake(t);
    const code = await it.run(
        ...['--branch', 'stable', '--npm', '@acme/cli'],
        ...['--crates', '', '--secrets', 'OTHER'],
    );
    assert.equal(code, 0, it.text());
    assert.deepEqual(it.changes, [
        'environment',
        'branch name=stable',
        'npm @acme/cli',
        'delete OTHER',
    ]);
});

test('asks for the second factor on the terminal, then goes on', async (t) => {
    const it = fake(t, { needsOtp: true });
    assert.equal(await it.run(), 0, it.text());
    assert.match(it.text(), /second factor/);
});

test('an npm account without a second factor is told so, before a token is asked', async (t) => {
    const it = fake(t, { forbidden: true });
    assert.equal(await it.run(), 1);
    assert.match(it.text(), /two-factor authentication/);
    assert.doesNotMatch(it.text(), /crates\.io needs a token|Unknown env/);
    assert.deepEqual(it.changes, []);
});

test('another publisher or environment stops it before any change', async (t) => {
    const other = {
        type: 'github',
        repository: 'acme/old',
        file: 'release.yml',
        environment: 'release',
        permissions: ['createPackage'],
    };
    const crate = {
        repository_owner: 'acme',
        repository_name: 'tool',
        workflow_filename: 'release.yml',
        environment: null,
    };
    for (const initial of [
        { npm: { '@acme/cli': other } },
        { crates: [crate] },
        { environment: { protection_rules: [{ type: 'wait_timer' }] } },
        {
            environment: {
                deployment_branch_policy: { custom_branch_policies: true },
            },
            branches: [{ name: 'main' }, { name: '*' }],
        },
    ]) {
        const it = fake(t, initial);
        assert.equal(await it.run(), 1);
        assert.match(it.text(), /Nothing was changed/);
        assert.deepEqual(it.changes, []);
    }
});

test('keeps the secrets when a package did not get set up', async (t) => {
    const it = fake(t, { dropWrites: true });
    assert.equal(await it.run(), 1);
    assert.match(it.text(), /no secret was deleted/);
    assert.ok(it.state.secrets.includes('NPM_TOKEN'));
});

test('keeps a secret that a workflow still uses', async (t) => {
    const it = fake(t, {
        workflow: `${WORKFLOW}
    env:
      A: \${{ secrets.NPM_TOKEN }}
      # B: \${{ secrets.CARGO_REGISTRY_TOKEN }}
`,
    });
    assert.equal(await it.run(), 1);
    assert.deepEqual(it.state.secrets, ['NPM_TOKEN', 'OTHER']);
});

test('stops when the workflow, a package or npm is not ready', async (t) => {
    for (const [initial, message] of [
        [{ workflow: 'jobs: {}' }, /id-token: write\n {2}environment: release/],
        [{ published: ['@acme/cli', 'acme'] }, /@acme\/linux \(npm\)/],
        [{ npmVersion: '11.14.9' }, /too old/],
    ]) {
        const it = fake(t, initial);
        assert.equal(await it.run(), 1);
        assert.match(it.text(), message);
        assert.deepEqual(it.changes, []);
    }
});

test('refuses names that are not names', async (t) => {
    const it = fake(t);
    assert.equal(await it.run('--npm', 'a;b'), 1);
    assert.equal(await it.run('--crates', '../me'), 1);
    assert.deepEqual(it.changes, []);
});

test('locks only after a release through trusted publishing', async (t) => {
    const early = fake(t);
    assert.equal(await early.run('--lock'), 1);
    assert.deepEqual(early.changes, []);

    const it = fake(t, { trusted: true });
    assert.equal(await it.run('--lock'), 0, it.text());
    assert.deepEqual(it.changes, [
        'lock @acme/cli',
        'lock @acme/linux',
        'lock acme',
    ]);
});
