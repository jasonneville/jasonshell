import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

// CI-01/02/03/04/07: the workflow must run on the default branch, cover every lane, pin the toolchain
// consistently with rust-toolchain.toml/.nvmrc and keep least-privilege permissions. Shape only; not a CI result.
const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8').replace(/\r\n/g, '\n');
const text = read('.github/workflows/windows-ci.yml');

/** Splits the `jobs:` mapping into { name: bodyText } by 2-space-indented keys. */
function jobs() {
  const body = text.slice(text.indexOf('\njobs:\n') + 7);
  const out = {};
  const re = /^ {2}([a-z-]+):\n([\s\S]*?)(?=^ {2}[a-z-]+:\n|(?![\s\S]))/gm;
  for (const m of body.matchAll(re)) out[m[1]] = m[2];
  return out;
}

test('push trigger targets master (the default branch), not main, and PRs run CI', () => {
  const push = text.match(/push:\n\s+branches:\n((?:\s+- .+\n)+)/);
  assert.ok(push, 'push.branches list not found');
  assert.match(push[1], /- master\s*$/m);
  assert.ok(!/- main\s*$/m.test(push[1]), 'stale main branch trigger');
  assert.match(text, /^\s{2}pull_request:/m);
});

test('every lane has its own job with a timeout', () => {
  const all = jobs();
  for (const name of ['check', 'build', 'node', 'component', 'browser', 'ram', 'rust-fmt', 'clippy', 'rust-test', 'audit']) {
    assert.ok(all[name], `missing job ${name}`);
    assert.match(all[name], /timeout-minutes: \d+/, `${name} needs timeout-minutes`);
  }
  const commands = {
    check: ['npm run check', 'npm run docs:check', 'npm run test:text-ratchet'], build: ['npm run build'], node: ['npm run test:node'],
    component: ['npm run test:component'], browser: ['npm run test:browser'], ram: ['npm run test:ram'], 'rust-fmt': ['npm run cargo:fmt'],
    clippy: ['npm run cargo:clippy'], 'rust-test': ['npm run cargo:test'],
  };
  for (const [name, runs] of Object.entries(commands)) for (const run of runs) assert.ok(all[name].includes(`run: ${run}\n`), `${name} must run ${run}`);
  assert.ok(!/npm run cargo:check/.test(text), 'cargo check after cargo test is redundant');
});

test('advisory lanes cannot block, blocking lanes cannot be advisory', () => {
  const all = jobs();
  assert.match(all.audit, /continue-on-error: true/, 'audit is advisory');
  for (const name of ['check', 'build', 'node', 'component', 'browser', 'ram', 'rust-fmt', 'rust-test', 'clippy']) assert.ok(!/continue-on-error/.test(all[name]), `${name} must block`);
});

test('permissions are least-privilege and concurrency cancels superseded runs', () => {
  assert.match(text, /^permissions:\n  contents: read\n/m);
  assert.ok(text.includes("cancel-in-progress: ${{ github.ref != 'refs/heads/master' }}"), 'no cancel for master pushes');
  assert.match(jobs().audit, /if: always\(\)/);
  const writes = [...text.matchAll(/^\s+(\w[\w-]*): write$/gm)].map((m) => m[1]);
  assert.deepEqual(writes, ['checks'], 'only the audit job may write checks');
  assert.ok(jobs().audit.includes('checks: write'));
});

test('rust toolchain pin matches rust-toolchain.toml and node comes from .nvmrc', () => {
  const channel = read('rust-toolchain.toml').match(/channel = "([^"]+)"/)?.[1];
  assert.ok(channel, 'rust-toolchain.toml channel');
  assert.match(text, new RegExp(`RUST_TOOLCHAIN: ${channel.replaceAll('.', '\\.')}\\n`));
  assert.match(read('rust-toolchain.toml'), /components = \["rustfmt", "clippy"\]/);
  assert.ok(!/node-version: \d/.test(text), 'node version must come from .nvmrc');
  assert.match(text, /node-version-file: \.nvmrc/);
  assert.match(read('.nvmrc').trim(), /^\d+\.\d+\.\d+$/);
  const pkg = JSON.parse(read('package.json'));
  assert.ok(Number(pkg.engines.node.match(/\d+/)[0]) <= Number(read('.nvmrc').split('.')[0]), '.nvmrc satisfies engines.node');
});

test('rust jobs cache cargo and keep the permission drift check', () => {
  const all = jobs();
  for (const name of ['clippy', 'rust-test']) assert.match(all[name], /uses: Swatinem\/rust-cache@v2\n\s+with:\n\s+workspaces: src-tauri/);
  assert.match(all['rust-test'], /Permission drift check/);
});
