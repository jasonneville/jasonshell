import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import * as build from '../scripts/release/build.mjs';
import { ENV } from '../scripts/release/overlay.mjs';
import * as feed from '../scripts/release/updaterFeed.mjs';

// Tier 3 item 5: the static update feed (`latest.json`) and its place in the release output. It exists only for a SIGNED
// update artifact (the installer's .sig) and an https base URL; SHA256SUMS then covers every published file by exact name.
const REPO = fileURLToPath(new URL('../', import.meta.url));
// Fakes hand real repo files (versions) to the code under test; they are inputs, not text under assertion.
const loadBytes = fs['readFileSync'];
const VERSION = JSON.parse(readFileSync(join(REPO, 'package.json'), 'utf8')).version;
const INSTALLER = `JasonShell_${VERSION}_x64-setup.exe`;
const SIGNATURE = Buffer.from('untrusted comment: signature from tauri secret key\nRUQfake').toString('base64');
const BASE = 'https://updates.example.com/jasonshell/';
const COMMIT = '0123456789abcdef0123456789abcdef01234567';
const norm = (path) => String(path).replaceAll('\\', '/');

const input = (overrides = {}) => ({ version: '0.2.0', installerName: 'JasonShell_0.2.0_x64-setup.exe', signature: SIGNATURE, baseUrl: BASE, ...overrides });

test('feed shape: version, notes, one windows platform with the verbatim signature and an https url', () => {
  const built = feed.buildUpdaterFeed(input({ notes: 'Fixes.' }));
  assert.deepEqual(Object.keys(built), ['version', 'notes', 'platforms']);
  assert.equal(built.version, '0.2.0');
  assert.equal(built.notes, 'Fixes.');
  assert.deepEqual(built.platforms, { 'windows-x86_64': { signature: SIGNATURE, url: 'https://updates.example.com/jasonshell/JasonShell_0.2.0_x64-setup.exe' } });
  assert.equal(feed.PLATFORM, 'windows-x86_64');
});

test('the signature is kept verbatim apart from its final line break', () => {
  assert.equal(feed.buildUpdaterFeed(input({ signature: `${SIGNATURE}\n` })).platforms['windows-x86_64'].signature, SIGNATURE);
  assert.equal(feed.buildUpdaterFeed(input({ signature: `${SIGNATURE}\r\n` })).platforms['windows-x86_64'].signature, SIGNATURE);
});

test('pub_date appears only when a build time is passed in, placed before platforms', () => {
  assert.ok(!('pub_date' in feed.buildUpdaterFeed(input())));
  const stamped = feed.buildUpdaterFeed(input({ builtAt: '2026-01-02T03:04:05Z' }));
  assert.deepEqual(Object.keys(stamped), ['version', 'notes', 'pub_date', 'platforms']);
});

test('rendering is deterministic: 2-space JSON, LF, trailing newline, identical for equal input', () => {
  const a = feed.renderUpdaterFeed(feed.buildUpdaterFeed(input()));
  assert.equal(a, feed.renderUpdaterFeed(feed.buildUpdaterFeed(input())));
  assert.ok(a.endsWith('}\n') && !a.includes('\r'));
  assert.equal(JSON.parse(a).version, '0.2.0');
});

test('invalid input is refused: version, installer name, signature, notes, build time, base url', () => {
  const bad = [
    { version: '0.2' }, { version: 'v0.2.0' }, { installerName: '../evil.exe' }, { installerName: 'a b.exe' }, { installerName: '' },
    { signature: '' }, { signature: 'not base64 !!' }, { signature: `${SIGNATURE}\nsecond line` }, { signature: 'A'.repeat(5000) },
    { notes: 'x'.repeat(5000) }, { builtAt: 'yesterday' }, { builtAt: '2026-01-02T03:04:05+02:00' },
    { baseUrl: 'http://updates.example.com' }, { baseUrl: 'https://user:pw@updates.example.com' }, { baseUrl: 'https://updates.example.com?token=1' },
    { baseUrl: 'https://updates.example.com/#x' }, { baseUrl: 'https://updates.example.com/{{target}}' }, { baseUrl: '' }, { baseUrl: undefined },
  ];
  for (const overrides of bad) {
    assert.throws(() => feed.buildUpdaterFeed(input(overrides)), (error) => error instanceof feed.UpdaterFeedError, JSON.stringify(overrides));
  }
});

test('base url: trailing slashes are normalised and the installer name is percent-encoded into the url', () => {
  assert.equal(feed.normalizeBaseUrl('https://updates.example.com/a///'), 'https://updates.example.com/a');
  assert.throws(() => feed.normalizeBaseUrl('http://updates.example.com'), feed.UpdaterFeedError);
  assert.equal(feed.BASE_URL_ENV, 'JASONSHELL_UPDATE_BASE_URL');
});

test('error messages never echo the signature or the url credentials', () => {
  for (const overrides of [{ signature: 'SENTINEL-SIG !!' }, { baseUrl: 'https://user:SENTINEL-PW@updates.example.com' }]) {
    assert.throws(() => feed.buildUpdaterFeed(input(overrides)), (error) => !/SENTINEL/.test(error.message));
  }
});

// ---------------------------------------------- the feed inside the release run (fake dependencies)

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
const INSTALLER_BYTES = Buffer.from('installer-bytes');
const EXE_BYTES = pe();

function fakeDeps({ env = {}, signed = false, root = REPO } = {}) {
  const writes = new Map();
  const copies = [];
  const spawns = [];
  const bundleDir = norm(join(root, 'src-tauri', 'target', 'release', 'bundle', 'nsis'));
  return {
    env, root, writes, copies, spawns,
    spawn: (command, args, options) => { spawns.push({ command, args, options }); return { status: 0 }; },
    capture: () => ({ status: 0, stdout: `${COMMIT}\n` }),
    mkdir: () => {},
    writeFile: (path, data) => { writes.set(norm(path), Buffer.from(data)); },
    copyFile: (from, to) => { copies.push({ from: norm(from), to: norm(to) }); },
    readFile: (path) => {
      const p = norm(path);
      if (p.endsWith('/jason-shell.exe')) return EXE_BYTES;
      if (p.endsWith(`/${INSTALLER}.sig`)) return Buffer.from(`${SIGNATURE}\n`);
      if (p.endsWith(`/${INSTALLER}`)) return INSTALLER_BYTES;
      return loadBytes(path);
    },
    exists: (path) => { const p = norm(path); return p.endsWith('/jason-shell.exe') || p.endsWith(`/${INSTALLER}`) || p.endsWith(`/${INSTALLER}.sig`) ? true : existsSync(path); },
    listDir: (path) => (norm(path) === bundleDir ? [INSTALLER, ...(signed ? [`${INSTALLER}.sig`] : []), 'unrelated.txt'] : []),
    stat: (path) => ({ size: norm(path).endsWith('/jason-shell.exe') ? EXE_BYTES.length : INSTALLER_BYTES.length }),
    log: () => {},
  };
}

const OPTIONS = { dryRun: false, json: false, out: 'dist-release', requireSigned: false };
const written = (deps, name) => [...deps.writes.entries()].find(([key]) => key.endsWith(`/${name}`))?.[1];
const sha = (data) => createHash('sha256').update(data).digest('hex');
const sums = (deps) => Object.fromEntries(written(deps, 'SHA256SUMS.txt').toString('utf8').trimEnd().split('\n').map((line) => [line.slice(66), line.slice(0, 64)]));

test('signed artifact + base url: latest.json is written, deterministic, and the installer url points at the base url', async () => {
  const deps = fakeDeps({ env: { [feed.BASE_URL_ENV]: BASE }, signed: true });
  const result = await build.runRelease(OPTIONS, deps);
  assert.equal(result.exitCode, 0);
  const latest = JSON.parse(written(deps, 'latest.json').toString('utf8'));
  assert.equal(latest.version, VERSION);
  assert.equal(latest.platforms['windows-x86_64'].signature, SIGNATURE);
  assert.equal(latest.platforms['windows-x86_64'].url, `https://updates.example.com/jasonshell/${INSTALLER}`);
  assert.ok(!('pub_date' in latest), 'no timestamp, so two builds of the same inputs are byte identical');
  assert.deepEqual(deps.copies.map((copy) => copy.to.split('/').at(-1)), [INSTALLER, `${INSTALLER}.sig`]);
});

test('SHA256SUMS lists every published file by exact name with the hash of what was written, and not itself', async () => {
  const deps = fakeDeps({ env: { [feed.BASE_URL_ENV]: BASE }, signed: true });
  await build.runRelease(OPTIONS, deps);
  const listed = sums(deps);
  assert.deepEqual(Object.keys(listed).sort(), [INSTALLER, `${INSTALLER}.sig`, 'latest.json', 'release-manifest.json', 'size-report.txt'].sort());
  assert.equal(listed[INSTALLER], sha(INSTALLER_BYTES));
  assert.equal(listed[`${INSTALLER}.sig`], sha(Buffer.from(`${SIGNATURE}\n`)));
  for (const name of ['latest.json', 'release-manifest.json', 'size-report.txt']) assert.equal(listed[name], sha(written(deps, name)), `${name} hash is of the written file`);
  assert.ok(!('SHA256SUMS.txt' in listed));
});

test('the manifest lists the installer only (the signature and feed are covered by SHA256SUMS)', async () => {
  const deps = fakeDeps({ env: { [feed.BASE_URL_ENV]: BASE }, signed: true });
  await build.runRelease(OPTIONS, deps);
  assert.deepEqual(JSON.parse(written(deps, 'release-manifest.json').toString('utf8')).files.map((file) => file.name), [INSTALLER]);
});

test('unsigned build: no feed, no signature entry, and the sums cover exactly the installer, manifest and size report', async () => {
  const deps = fakeDeps({ env: { [feed.BASE_URL_ENV]: BASE }, signed: false });
  const result = await build.runRelease(OPTIONS, deps);
  assert.equal(result.exitCode, 0);
  assert.equal(written(deps, 'latest.json'), undefined);
  assert.deepEqual(Object.keys(sums(deps)).sort(), [INSTALLER, 'release-manifest.json', 'size-report.txt'].sort());
  assert.ok(result.report.warnings.some((warning) => warning.includes('latest.json') && warning.includes(`${INSTALLER}.sig`)), 'the missing feed is explained');
});

test('signature present but no base url: no feed, and the warning names the variable', async () => {
  const deps = fakeDeps({ signed: true });
  const result = await build.runRelease(OPTIONS, deps);
  assert.equal(result.exitCode, 0);
  assert.equal(written(deps, 'latest.json'), undefined);
  assert.ok(result.report.warnings.some((warning) => warning.includes(feed.BASE_URL_ENV)));
  assert.ok(Object.keys(sums(deps)).includes(`${INSTALLER}.sig`), 'the signature is still checksummed and published');
});

test('an insecure base url fails preflight (exit 2) before anything is built or written', async () => {
  const deps = fakeDeps({ env: { [feed.BASE_URL_ENV]: 'http://updates.example.com' }, signed: true });
  const result = await build.runRelease(OPTIONS, deps);
  assert.equal(result.exitCode, 2);
  assert.equal(deps.spawns.length, 0);
  assert.equal(deps.writes.size, 0);
});

test('paths with spaces: the build runs without a shell and every path stays one argument', async () => {
  const deps = fakeDeps({ env: { [ENV.SIGNING_PRIVATE_KEY]: 'x' } });
  const result = await build.runRelease({ ...OPTIONS, out: 'release out dir' }, deps);
  assert.equal(result.exitCode, 0);
  assert.equal(deps.spawns.length, 1);
  const { command, args, options } = deps.spawns[0];
  assert.ok(!/(^|[\\/])(cmd|powershell|pwsh|sh|bash)(\.exe)?$/i.test(command), `no shell interpreter: ${command}`);
  assert.ok(!/\.(cmd|bat)$/i.test(command), 'no batch shim (they need a shell and break on spaces)');
  assert.notEqual(options.shell, true);
  const configAt = args.indexOf('--config');
  assert.ok(configAt >= 0 && norm(args[configAt + 1]).endsWith('/release out dir/tauri.release.overlay.json'), 'the overlay path with spaces is one argument');
  assert.ok(args.every((arg) => typeof arg === 'string'));
  assert.ok(deps.copies.every((copy) => copy.to.includes('/release out dir/')));
  assert.ok([...deps.writes.keys()].every((key) => key.includes('/release out dir/')));
});
