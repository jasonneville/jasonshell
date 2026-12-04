import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import * as build from '../scripts/release/build.mjs';
import * as overlayLib from '../scripts/release/overlay.mjs';

// Release lane "a stranger can install in 2 minutes": the updater feed defaults to GitHub Releases.
// Contract (to be implemented in scripts/release/overlay.mjs, consumed by build.mjs):
//   resolveUpdaterConfig(env, { version }) -> { enabled, endpoints, endpointsSource, baseUrl, baseUrlSource, reason }
//     endpointsSource / baseUrlSource: 'explicit' | 'derived' | 'none'. No network, no fs. Explicit env always wins.
//   buildOverlay(env) uses the same endpoint resolution; summary.endpointsSource is 'explicit' | 'derived' when configured.
//   runRelease report gains report.updaterFeed = { endpoints, endpointsSource, baseUrl, baseUrlSource } and the dry run
//   prints one line per value that contains the URL and the word "explicit" or "derived".
const REPO = fileURLToPath(new URL('../', import.meta.url));
const VERSION = JSON.parse(readFileSync(join(REPO, 'package.json'), 'utf8')).version;
const { ENV, buildOverlay } = overlayLib;
const PUBKEY = Buffer.from('untrusted comment: minisign public key: 0123456789ABCDEF\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\n').toString('base64');
const REPO_NAME = 'octo-org/jason.shell_x';
const DERIVED_ENDPOINT = `https://github.com/${REPO_NAME}/releases/latest/download/latest.json`;
const derivedBase = (version) => `https://github.com/${REPO_NAME}/releases/download/v${version}`;
const EXPLICIT_ENDPOINT = 'https://updates.example.com/jasonshell/latest.json';
const EXPLICIT_BASE = 'https://cdn.example.com/jasonshell';

const resolve = (env, version = '1.2.3') => {
  assert.equal(typeof overlayLib.resolveUpdaterConfig, 'function', 'overlay.mjs must export resolveUpdaterConfig(env, { version })');
  return overlayLib.resolveUpdaterConfig(env, { version });
};
const pub = { [ENV.UPDATER_PUBKEY]: PUBKEY };

test('pubkey + GITHUB_REPOSITORY, no endpoints: one GitHub Releases latest.json endpoint, marked derived', () => {
  const config = resolve({ ...pub, GITHUB_REPOSITORY: REPO_NAME });
  assert.equal(config.enabled, true);
  assert.deepEqual(config.endpoints, [DERIVED_ENDPOINT]);
  assert.equal(config.endpointsSource, 'derived');
});

test('explicit endpoints always win over GITHUB_REPOSITORY', () => {
  const config = resolve({ ...pub, [ENV.UPDATER_ENDPOINTS]: `${EXPLICIT_ENDPOINT}, https://b.example.com/l.json`, GITHUB_REPOSITORY: REPO_NAME });
  assert.equal(config.enabled, true);
  assert.deepEqual(config.endpoints, [EXPLICIT_ENDPOINT, 'https://b.example.com/l.json']);
  assert.equal(config.endpointsSource, 'explicit');
});

test('whitespace-only explicit endpoints count as unset, so the derived default applies', () => {
  const config = resolve({ ...pub, [ENV.UPDATER_ENDPOINTS]: '   ', GITHUB_REPOSITORY: ` ${REPO_NAME} ` });
  assert.deepEqual(config.endpoints, [DERIVED_ENDPOINT]);
  assert.equal(config.endpointsSource, 'derived');
});

test('pubkey without endpoints and without repository: disabled with a plain reason naming what is missing', () => {
  for (const env of [{ ...pub }, { ...pub, GITHUB_REPOSITORY: '' }, { ...pub, GITHUB_REPOSITORY: '   ' }]) {
    const config = resolve(env);
    assert.equal(config.enabled, false, JSON.stringify(env));
    assert.deepEqual(config.endpoints, []);
    assert.equal(config.endpointsSource, 'none');
    assert.match(config.reason, /JASONSHELL_UPDATER_ENDPOINTS|GITHUB_REPOSITORY/);
  }
});

test('no pubkey: updater disabled even when a repository is known (a feed without a verification key is useless)', () => {
  const config = resolve({ GITHUB_REPOSITORY: REPO_NAME });
  assert.equal(config.enabled, false);
  assert.match(config.reason, /JASONSHELL_UPDATER_PUBKEY/);
});

const INVALID_REPOSITORIES = [
  'owner', 'owner/', '/repo', 'owner/repo/extra', 'owner//repo', 'own er/repo', 'owner/re po', 'owner/repo?x=1', 'owner/repo#frag',
  'owner/repo\n', 'ow@ner/repo', 'owner:pw@evil.example/repo', 'https://github.com/owner/repo', 'owner\\repo', 'ow_ner/repo', 'owner/rep%6f',
  'owner/..', 'owner/.', '../repo/x', 'owner/repo;calc', 'owner/$(id)', 'ünicode/repo',
];

test('invalid GITHUB_REPOSITORY is rejected strictly: nothing is derived, endpoints and base URL stay unset', () => {
  for (const GITHUB_REPOSITORY of INVALID_REPOSITORIES) {
    const config = resolve({ ...pub, GITHUB_REPOSITORY });
    assert.equal(config.enabled, false, JSON.stringify(GITHUB_REPOSITORY));
    assert.deepEqual(config.endpoints, [], JSON.stringify(GITHUB_REPOSITORY));
    assert.equal(config.endpointsSource, 'none');
    assert.equal(config.baseUrl, undefined, JSON.stringify(GITHUB_REPOSITORY));
    assert.equal(config.baseUrlSource, 'none');
    assert.match(config.reason, /GITHUB_REPOSITORY/, 'the reason names the offending variable, not its value');
  }
});

test('valid repository shapes are accepted', () => {
  for (const name of ['a/b', 'Octo-Org/repo.name_1', 'o-1/r-2', 'owner/.github', 'owner/repo...x']) {
    const config = resolve({ ...pub, GITHUB_REPOSITORY: name });
    assert.deepEqual(config.endpoints, [`https://github.com/${name}/releases/latest/download/latest.json`], name);
  }
});

test('base URL: derived from the repository and the exact version; prerelease versions are not mangled', () => {
  for (const version of ['0.1.0', '12.34.56', '1.0.0-rc.1']) {
    const config = resolve({ GITHUB_REPOSITORY: REPO_NAME }, version);
    assert.equal(config.baseUrl, derivedBase(version));
    assert.equal(config.baseUrlSource, 'derived');
  }
});

test('base URL: explicit JASONSHELL_UPDATE_BASE_URL wins (normalized, trailing slash dropped)', () => {
  const config = resolve({ GITHUB_REPOSITORY: REPO_NAME, JASONSHELL_UPDATE_BASE_URL: `${EXPLICIT_BASE}/` });
  assert.equal(config.baseUrl, EXPLICIT_BASE);
  assert.equal(config.baseUrlSource, 'explicit');
});

test('base URL: neither explicit value nor repository means unset', () => {
  const config = resolve({});
  assert.equal(config.baseUrl, undefined);
  assert.equal(config.baseUrlSource, 'none');
  assert.equal(config.enabled, false);
});

test('buildOverlay: derived endpoint reaches the overlay updater block and the summary says derived', () => {
  const { overlay, summary } = buildOverlay({ ...pub, GITHUB_REPOSITORY: REPO_NAME });
  assert.deepEqual(overlay.plugins.updater.endpoints, [DERIVED_ENDPOINT]);
  assert.equal(overlay.plugins.updater.pubkey, PUBKEY);
  assert.equal(summary.updater, 'configured');
  assert.equal(summary.endpointsSource, 'derived');
});

test('buildOverlay: explicit endpoints win and the summary says explicit', () => {
  const { overlay, summary } = buildOverlay({ ...pub, [ENV.UPDATER_ENDPOINTS]: EXPLICIT_ENDPOINT, GITHUB_REPOSITORY: REPO_NAME });
  assert.deepEqual(overlay.plugins.updater.endpoints, [EXPLICIT_ENDPOINT]);
  assert.equal(summary.endpointsSource, 'explicit');
});

test('buildOverlay: pubkey without endpoints and without a valid repository keeps failing plainly (incomplete-updater), never derives', () => {
  for (const env of [{ ...pub }, { ...pub, GITHUB_REPOSITORY: 'not a repo' }, { ...pub, GITHUB_REPOSITORY: 'owner/..' }]) {
    assert.throws(() => buildOverlay(env), (error) => error instanceof overlayLib.OverlayError && error.code === 'incomplete-updater', JSON.stringify(env));
  }
});

test('buildOverlay: endpoints without a pubkey still fail, a repository does not substitute for the key', () => {
  assert.throws(() => buildOverlay({ [ENV.UPDATER_ENDPOINTS]: EXPLICIT_ENDPOINT, GITHUB_REPOSITORY: REPO_NAME }), (error) => error.code === 'incomplete-updater' && error.field === ENV.UPDATER_PUBKEY);
});

test('buildOverlay: GITHUB_REPOSITORY alone changes nothing (unsigned, updater disabled, same overlay as an empty environment)', () => {
  assert.deepEqual(buildOverlay({ GITHUB_REPOSITORY: REPO_NAME }).overlay, buildOverlay({}).overlay);
  assert.equal(buildOverlay({ GITHUB_REPOSITORY: REPO_NAME }).summary.updater, 'disabled');
});

// ---- build.mjs: dry-run plan and real-run latest.json, against fake deps (no spawn, no network) ----

const norm = (path) => String(path).replaceAll('\\', '/');
const loadBytes = fs['readFileSync'];
const forbidden = (name) => () => { throw new Error(`dry run must not call deps.${name}`); };
const dryDeps = (env, lines) => ({
  env, spawn: forbidden('spawn'), capture: forbidden('capture'), mkdir: forbidden('mkdir'), writeFile: forbidden('writeFile'),
  copyFile: forbidden('copyFile'), readFile: (path) => loadBytes(path), exists: () => false, listDir: forbidden('listDir'),
  log: (line) => lines.push(line),
});
const DRY = { dryRun: true, json: false, out: 'dist-release', requireSigned: false };
const lineWith = (lines, needle) => lines.filter((line) => line.includes(needle));

test('dry run: derived endpoint and base URL are printed with their URLs and the word derived', async () => {
  const lines = [];
  const result = await build.runRelease(DRY, dryDeps({ ...pub, GITHUB_REPOSITORY: REPO_NAME }, lines));
  assert.equal(result.exitCode, 0, lines.join('\n'));
  const endpointLines = lineWith(lines, DERIVED_ENDPOINT);
  const baseLines = lineWith(lines, derivedBase(VERSION));
  assert.equal(endpointLines.length, 1, lines.join('\n'));
  assert.equal(baseLines.length, 1, lines.join('\n'));
  assert.match(endpointLines[0], /derived/i);
  assert.match(baseLines[0], /derived/i);
  assert.doesNotMatch(endpointLines[0] + baseLines[0], /explicit/i);
  assert.equal(result.report.updater, 'configured');
  assert.equal(result.report.updaterFeed.endpointsSource, 'derived');
  assert.equal(result.report.updaterFeed.baseUrlSource, 'derived');
  assert.deepEqual(result.report.updaterFeed.endpoints, [DERIVED_ENDPOINT]);
  assert.equal(result.report.updaterFeed.baseUrl, derivedBase(VERSION));
});

test('dry run: explicit values are printed with the word explicit and no GitHub URL is derived over them', async () => {
  const lines = [];
  const env = { ...pub, [ENV.UPDATER_ENDPOINTS]: EXPLICIT_ENDPOINT, JASONSHELL_UPDATE_BASE_URL: `${EXPLICIT_BASE}/`, GITHUB_REPOSITORY: REPO_NAME };
  const result = await build.runRelease(DRY, dryDeps(env, lines));
  assert.equal(result.exitCode, 0, lines.join('\n'));
  const endpointLines = lineWith(lines, EXPLICIT_ENDPOINT);
  const baseLines = lineWith(lines, EXPLICIT_BASE);
  assert.equal(endpointLines.length, 1);
  assert.equal(baseLines.length, 1);
  assert.match(endpointLines[0], /explicit/i);
  assert.match(baseLines[0], /explicit/i);
  assert.ok(!lines.join('\n').includes('github.com/'), 'nothing derived from GITHUB_REPOSITORY when explicit values exist');
  assert.equal(result.report.updaterFeed.endpointsSource, 'explicit');
  assert.equal(result.report.updaterFeed.baseUrlSource, 'explicit');
});

test('dry run: no pubkey and no repository keeps today\'s plain output (unsigned, updater disabled, nothing derived)', async () => {
  const lines = [];
  const result = await build.runRelease(DRY, dryDeps({}, lines));
  assert.equal(result.exitCode, 0);
  assert.equal(result.report.updater, 'disabled');
  assert.match(lines.join('\n'), /updater: disabled/);
  assert.ok(!lines.join('\n').includes('github.com/'));
});

test('dry run: an invalid GITHUB_REPOSITORY with no explicit config is ignored (exit 0), never derived into a URL', async () => {
  for (const GITHUB_REPOSITORY of ['owner', 'owner/..', 'a b/c', 'https://github.com/o/r']) {
    const lines = [];
    const result = await build.runRelease(DRY, dryDeps({ GITHUB_REPOSITORY }, lines));
    assert.equal(result.exitCode, 0, GITHUB_REPOSITORY);
    assert.equal(result.report.updater, 'disabled');
    assert.ok(!lines.join('\n').includes('releases/download'), GITHUB_REPOSITORY);
    assert.ok(!lines.join('\n').includes('releases/latest'), GITHUB_REPOSITORY);
  }
});

test('dry run: pubkey + invalid repository + no endpoints fails preflight like today (exit 2, incomplete-updater message)', async () => {
  const lines = [];
  const errors = [];
  const result = await build.runRelease(DRY, { ...dryDeps({ ...pub, GITHUB_REPOSITORY: 'owner' }, lines), logError: (line) => errors.push(line) });
  assert.equal(result.exitCode, 2);
  assert.match(errors.join('\n'), /JASONSHELL_UPDATER_ENDPOINTS/);
});

// Full run with a signed update artifact: latest.json must carry the derived installer URL for the exact version.
const COMMIT = '0123456789abcdef0123456789abcdef01234567';
const INSTALLER = `JasonShell_${VERSION}_x64-setup.exe`;
const SIG_TEXT = `${Buffer.from('untrusted comment: signature\nRUQsignaturebytes\n').toString('base64')}\n`;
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
function signedRunDeps(env) {
  const writes = new Map();
  const bundleDir = norm(join(REPO, 'src-tauri', 'target', 'release', 'bundle', 'nsis'));
  const exe = pe();
  return {
    env, root: REPO, writes,
    spawn: () => ({ status: 0 }),
    capture: () => ({ status: 0, stdout: `${COMMIT}\n` }),
    mkdir: () => {},
    writeFile: (path, data) => { writes.set(norm(path), Buffer.from(data)); },
    copyFile: () => {},
    readFile: (path) => {
      const p = norm(path);
      if (p.endsWith('/jason-shell.exe')) return exe;
      if (p.endsWith(`/${INSTALLER}.sig`)) return Buffer.from(SIG_TEXT);
      if (p.endsWith(`/${INSTALLER}`)) return Buffer.from('installer-bytes');
      return loadBytes(path);
    },
    exists: (path) => (norm(path).endsWith('/jason-shell.exe') || norm(path).endsWith(`/${INSTALLER}`) ? true : existsSync(path)),
    listDir: (path) => (norm(path) === bundleDir ? [INSTALLER, `${INSTALLER}.sig`] : []),
    stat: () => ({ size: 100 }),
    log: () => {},
  };
}
const written = (deps, name) => deps.writes.get([...deps.writes.keys()].find((key) => key.endsWith(`/${name}`)));
const FULL = { dryRun: false, json: false, out: 'dist-release', requireSigned: false };
const signedEnv = (extra) => ({ ...pub, TAURI_SIGNING_PRIVATE_KEY: 'SENTINEL-KEY-not-printed', ...extra });

test('full run: latest.json installer URL uses the derived GitHub Releases base for the exact built version', async () => {
  const deps = signedRunDeps(signedEnv({ GITHUB_REPOSITORY: REPO_NAME }));
  const result = await build.runRelease(FULL, deps);
  assert.equal(result.exitCode, 0);
  const feedBytes = written(deps, 'latest.json');
  assert.ok(feedBytes, 'latest.json is written');
  const feed = JSON.parse(feedBytes.toString('utf8'));
  assert.equal(feed.version, VERSION);
  assert.equal(feed.platforms['windows-x86_64'].url, `${derivedBase(VERSION)}/${encodeURIComponent(INSTALLER)}`);
  const overlay = JSON.parse(written(deps, 'tauri.release.overlay.json').toString('utf8'));
  assert.deepEqual(overlay.plugins.updater.endpoints, [DERIVED_ENDPOINT]);
  const sums = written(deps, 'SHA256SUMS.txt').toString('utf8');
  assert.ok(sums.includes(`${createHash('sha256').update(feedBytes).digest('hex')}  latest.json`), 'the derived latest.json is covered by SHA256SUMS.txt');
});

test('full run: explicit base URL wins over the derived one in latest.json', async () => {
  const deps = signedRunDeps(signedEnv({ GITHUB_REPOSITORY: REPO_NAME, JASONSHELL_UPDATE_BASE_URL: EXPLICIT_BASE, [ENV.UPDATER_ENDPOINTS]: EXPLICIT_ENDPOINT }));
  const result = await build.runRelease(FULL, deps);
  assert.equal(result.exitCode, 0);
  assert.equal(JSON.parse(written(deps, 'latest.json').toString('utf8')).platforms['windows-x86_64'].url, `${EXPLICIT_BASE}/${encodeURIComponent(INSTALLER)}`);
});

test('full run: no repository and no base URL still means no latest.json (warning, exit 0)', async () => {
  const deps = signedRunDeps({ TAURI_SIGNING_PRIVATE_KEY: 'x' });
  const result = await build.runRelease(FULL, deps);
  assert.equal(result.exitCode, 0);
  assert.equal(written(deps, 'latest.json'), undefined);
});
