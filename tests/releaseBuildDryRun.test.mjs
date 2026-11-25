import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import * as build from '../scripts/release/build.mjs';
import { ENV } from '../scripts/release/overlay.mjs';

// Tier 3 item 5: `npm run release:build [-- --dry-run]` (preflight, overlay, build, checksums, size report).
// The dry run is the E2E for this pipeline: it must list the steps and perform NO build, spawn, write or network call.
const REPO = fileURLToPath(new URL('../', import.meta.url));
const SCRIPT = fileURLToPath(new URL('../scripts/release/build.mjs', import.meta.url));
const VERSION = JSON.parse(readFileSync(join(REPO, 'package.json'), 'utf8')).version;
const SECRET = 'SENTINEL-PRIVATE-KEY-5d41402abc4b2a76';
// Fakes hand real repo files (versions) to the code under test; they are inputs, not text under assertion.
const loadBytes = fs['readFileSync'];
const norm = (path) => String(path).replaceAll('\\', '/');
const STEP_IDS = ['preflight', 'verify-versions', 'overlay', 'tauri-build', 'collect-artifacts', 'checksums', 'size-report', 'manifest'];

const forbidden = (name) => () => { throw new Error(`dry run must not call deps.${name}`); };
const noEffects = (env = {}) => ({
  env,
  spawn: forbidden('spawn'), capture: forbidden('capture'), mkdir: forbidden('mkdir'), writeFile: forbidden('writeFile'),
  copyFile: forbidden('copyFile'), readFile: (path) => loadBytes(path), exists: () => false, listDir: forbidden('listDir'),
  log: () => {},
});

test('package.json scripts: release:build runs the release script', () => {
  const scripts = JSON.parse(readFileSync(join(REPO, 'package.json'), 'utf8')).scripts;
  assert.equal(scripts['release:build'], 'node scripts/release/build.mjs');
});

test('parseArgs: flags and defaults', () => {
  assert.deepEqual(build.parseArgs([]), { dryRun: false, json: false, out: 'dist-release', requireSigned: false });
  assert.deepEqual(build.parseArgs(['--dry-run', '--json', '--out', 'x', '--require-signed']), { dryRun: true, json: true, out: 'x', requireSigned: true });
});

test('parseArgs: unknown flags, missing values and positional arguments are usage errors', () => {
  for (const argv of [['--frobnicate'], ['--out'], ['--out', '--dry-run'], ['stray'], ['--dry-run=yes']]) {
    assert.throws(() => build.parseArgs(argv), (error) => error.code === 'usage', JSON.stringify(argv));
  }
});

test('planRelease lists the fixed step order and builds only the NSIS bundle with the overlay', () => {
  const steps = build.planRelease({ out: 'dist-release' });
  assert.deepEqual(steps.map((step) => step.id), STEP_IDS);
  for (const step of steps) assert.ok(typeof step.title === 'string' && step.title.length > 0, step.id);
  const tauri = steps.find((step) => step.id === 'tauri-build');
  assert.ok(tauri.command.includes('build') && tauri.command.includes('--bundles') && tauri.command.includes('nsis'));
  const configAt = tauri.command.indexOf('--config');
  assert.ok(configAt >= 0 && norm(tauri.command[configAt + 1]).endsWith('dist-release/tauri.release.overlay.json'));
  assert.ok(!tauri.command.includes('--debug'), 'release build is never a debug build');
  assert.ok(!tauri.command.includes('--no-bundle'));
});

test('dry run: exit 0, steps listed, unsigned and updater disabled by default, nothing executed', async () => {
  const lines = [];
  const result = await build.runRelease({ dryRun: true, json: false, out: 'dist-release', requireSigned: false }, { ...noEffects(), log: (line) => lines.push(line) });
  assert.equal(result.exitCode, 0);
  assert.deepEqual(result.report.steps.map((step) => step.id), STEP_IDS);
  assert.equal(result.report.dryRun, true);
  assert.equal(result.report.version, VERSION);
  assert.equal(result.report.signed, false);
  assert.equal(result.report.updater, 'disabled');
  const output = lines.join('\n');
  for (const id of STEP_IDS) assert.ok(output.includes(id), `log lists ${id}`);
  assert.ok(/unsigned/i.test(output), 'unsigned is stated plainly');
});

test('dry run with configuration reports it truthfully and still leaks no secret', async () => {
  const pubkey = Buffer.from('untrusted comment: minisign public key: 0123456789ABCDEF\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\n').toString('base64');
  const lines = [];
  const env = {
    [ENV.UPDATER_PUBKEY]: pubkey, [ENV.UPDATER_ENDPOINTS]: 'https://updates.example.com/latest.json',
    [ENV.SIGN_THUMBPRINT]: '0123456789abcdef0123456789abcdef01234567', [ENV.SIGNING_PRIVATE_KEY]: SECRET, TAURI_SIGNING_PRIVATE_KEY_PASSWORD: `${SECRET}-pw`,
  };
  const result = await build.runRelease({ dryRun: true, json: true, out: 'dist-release', requireSigned: false }, { ...noEffects(env), log: (line) => lines.push(line) });
  assert.equal(result.exitCode, 0);
  assert.equal(result.report.signed, true);
  assert.equal(result.report.updater, 'configured');
  const everything = lines.join('\n') + JSON.stringify(result.report);
  assert.ok(!everything.includes(SECRET), 'private key value must never be printed');
});

test('dry run still validates input: bad endpoint and --require-signed without a certificate exit 2', async () => {
  const bad = await build.runRelease({ dryRun: true, json: false, out: 'o', requireSigned: false }, { ...noEffects({ [ENV.UPDATER_PUBKEY]: 'x', [ENV.UPDATER_ENDPOINTS]: 'http://a.example.com/x' }), log: () => {} });
  assert.equal(bad.exitCode, 2);
  const lines = [];
  const unsigned = await build.runRelease({ dryRun: true, json: false, out: 'o', requireSigned: true }, { ...noEffects(), log: (line) => lines.push(line) });
  assert.equal(unsigned.exitCode, 2);
  assert.ok(lines.join('\n').includes(ENV.SIGN_THUMBPRINT));
});

test('cli --dry-run --json: valid JSON on stdout, exit 0, creates no output directory', () => {
  const dir = mkdtempSync(join(tmpdir(), 'release-dry-'));
  try {
    const out = join(dir, 'out');
    const result = spawnSync(process.execPath, [SCRIPT, '--dry-run', '--json', '--out', out], {
      encoding: 'utf8', cwd: REPO,
      env: { SystemRoot: process.env.SystemRoot, PATH: process.env.PATH, [ENV.SIGNING_PRIVATE_KEY]: SECRET },
    });
    assert.equal(result.status, 0, result.stderr);
    const report = JSON.parse(result.stdout);
    assert.deepEqual(report.steps.map((step) => step.id), STEP_IDS);
    assert.equal(report.dryRun, true);
    assert.equal(report.version, VERSION);
    assert.ok(!(result.stdout + result.stderr).includes(SECRET));
    assert.ok(!existsSync(out), 'dry run creates nothing');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('cli usage error exits 2', () => {
  assert.equal(spawnSync(process.execPath, [SCRIPT, '--frobnicate'], { encoding: 'utf8', cwd: REPO }).status, 2);
});

// ---- full run against fake dependencies (no real build, no real spawn) ----

function pe() {
  const buffer = Buffer.alloc(0x80 + 4 + 20 + 0xf0 + 40);
  buffer.write('MZ', 0, 'latin1');
  buffer.writeUInt32LE(0x80, 0x3c);
  buffer.write('PE\0\0', 0x80, 'latin1');
  buffer.writeUInt16LE(0x8664, 0x84);
  buffer.writeUInt16LE(1, 0x86);
  buffer.writeUInt16LE(0xf0, 0x94);
  buffer.writeUInt16LE(0x20b, 0x98);
  buffer.write('.text', 0x80 + 4 + 20 + 0xf0, 'latin1');
  buffer.writeUInt32LE(4096, 0x80 + 4 + 20 + 0xf0 + 8);
  buffer.writeUInt32LE(4096, 0x80 + 4 + 20 + 0xf0 + 16);
  return buffer;
}

const COMMIT = '0123456789abcdef0123456789abcdef01234567';
const INSTALLER = `JasonShell_${VERSION}_x64-setup.exe`;
const INSTALLER_BYTES = Buffer.from('installer-bytes');
const EXE_BYTES = pe();

function fakeDeps({ env = {}, spawnStatus = 0, installerPresent = true } = {}) {
  const calls = [];
  const writes = new Map();
  const bundleDir = norm(join(REPO, 'src-tauri', 'target', 'release', 'bundle', 'nsis'));
  const deps = {
    env,
    root: REPO,
    calls,
    writes,
    spawn: (command, args, options) => { calls.push({ kind: 'spawn', command, args, options }); return { status: spawnStatus }; },
    capture: (command, args) => { calls.push({ kind: 'capture', command, args }); return { status: 0, stdout: `${COMMIT}\n` }; },
    mkdir: (path) => { calls.push({ kind: 'mkdir', path: norm(path) }); },
    writeFile: (path, data) => { calls.push({ kind: 'write', path: norm(path) }); writes.set(norm(path), Buffer.from(data)); },
    copyFile: (from, to) => { calls.push({ kind: 'copy', from: norm(from), to: norm(to) }); },
    readFile: (path) => {
      const p = norm(path);
      if (p.endsWith('/jason-shell.exe')) return EXE_BYTES;
      if (p.endsWith(`/${INSTALLER}`)) return INSTALLER_BYTES;
      return loadBytes(path);
    },
    exists: (path) => {
      const p = norm(path);
      if (p.endsWith('/jason-shell.exe')) return true;
      if (p.endsWith(`/${INSTALLER}`)) return installerPresent;
      return existsSync(path);
    },
    listDir: (path) => (norm(path) === bundleDir ? (installerPresent ? [INSTALLER, 'unrelated.txt'] : ['unrelated.txt']) : []),
    stat: (path) => ({ size: norm(path).endsWith('/jason-shell.exe') ? EXE_BYTES.length : INSTALLER_BYTES.length }),
    log: (line) => calls.push({ kind: 'log', line }),
  };
  return deps;
}

const OPTIONS = { dryRun: false, json: false, out: 'dist-release', requireSigned: false };
const outFile = (deps, name) => [...deps.writes.keys()].find((key) => key.endsWith(`/${name}`));

test('full run: overlay is written before the single build spawn; artifacts, checksums, size report and manifest follow', async () => {
  const deps = fakeDeps({ env: { [ENV.SIGNING_PRIVATE_KEY]: SECRET } });
  const result = await build.runRelease(OPTIONS, deps);
  assert.equal(result.exitCode, 0, JSON.stringify(deps.calls.filter((call) => call.kind === 'log')));
  const kinds = deps.calls.filter((call) => call.kind !== 'log' && call.kind !== 'capture');
  const spawns = kinds.filter((call) => call.kind === 'spawn');
  assert.equal(spawns.length, 1, 'exactly one build process');
  const overlayWrite = kinds.findIndex((call) => call.kind === 'write' && call.path.endsWith('/tauri.release.overlay.json'));
  assert.ok(overlayWrite >= 0 && overlayWrite < kinds.indexOf(spawns[0]), 'overlay written before the build');
  assert.deepEqual(JSON.parse(deps.writes.get(outFile(deps, 'tauri.release.overlay.json')).toString('utf8')), { bundle: { createUpdaterArtifacts: false } });
  assert.ok(spawns[0].args.includes('--bundles') && spawns[0].args.includes('nsis'));
  assert.equal(spawns[0].options.env[ENV.SIGNING_PRIVATE_KEY], SECRET, 'secrets reach the build only through the environment');
  const argv = JSON.stringify([spawns[0].command, spawns[0].args]);
  assert.ok(!argv.includes(SECRET), 'secrets are never passed on the command line');

  const copies = kinds.filter((call) => call.kind === 'copy');
  assert.equal(copies.length, 1);
  assert.ok(copies[0].from.endsWith(`/bundle/nsis/${INSTALLER}`) && copies[0].to.endsWith(`/dist-release/${INSTALLER}`));

  const sums = deps.writes.get(outFile(deps, 'SHA256SUMS.txt')).toString('utf8');
  assert.ok(sums.includes(`${createHash('sha256').update(INSTALLER_BYTES).digest('hex')}  ${INSTALLER}\n`));
  const manifest = JSON.parse(deps.writes.get(outFile(deps, 'release-manifest.json')).toString('utf8'));
  assert.equal(manifest.version, VERSION);
  assert.equal(manifest.commit, COMMIT);
  assert.equal(manifest.signed, false);
  assert.equal(manifest.updater, 'disabled');
  assert.deepEqual(manifest.files.map((file) => file.name), [INSTALLER]);
  assert.equal(manifest.files[0].size, INSTALLER_BYTES.length);
  const report = deps.writes.get(outFile(deps, 'size-report.txt')).toString('utf8');
  assert.ok(report.includes('jason-shell.exe') && report.includes(INSTALLER) && report.includes('.text'));

  const everythingWritten = [...deps.writes.values()].map((buffer) => buffer.toString('utf8')).join('\n') + deps.calls.filter((call) => call.kind === 'log').map((call) => call.line).join('\n');
  assert.ok(!everythingWritten.includes(SECRET), 'no secret in any output or log');
});

test('a failing build stops the pipeline: no checksums, manifest or copy, non-zero exit', async () => {
  const deps = fakeDeps({ spawnStatus: 1 });
  const result = await build.runRelease(OPTIONS, deps);
  assert.notEqual(result.exitCode, 0);
  assert.equal(outFile(deps, 'SHA256SUMS.txt'), undefined);
  assert.equal(outFile(deps, 'release-manifest.json'), undefined);
  assert.equal(deps.calls.filter((call) => call.kind === 'copy').length, 0);
});

test('a build that produced no installer is an error, not an empty release', async () => {
  const deps = fakeDeps({ installerPresent: false });
  const result = await build.runRelease(OPTIONS, deps);
  assert.notEqual(result.exitCode, 0);
  assert.equal(outFile(deps, 'release-manifest.json'), undefined);
});

test('a version mismatch fails preflight before anything is written or built', async () => {
  const deps = fakeDeps();
  const realRead = deps.readFile;
  deps.readFile = (path) => (norm(path).endsWith('/src-tauri/tauri.conf.json') ? Buffer.from(JSON.stringify({ version: '99.0.0' })) : realRead(path));
  const result = await build.runRelease(OPTIONS, deps);
  assert.notEqual(result.exitCode, 0);
  assert.equal(deps.calls.filter((call) => call.kind === 'spawn' || call.kind === 'write').length, 0);
});
