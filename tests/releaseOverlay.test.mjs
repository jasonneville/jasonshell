import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import * as overlayLib from '../scripts/release/overlay.mjs';

// Tier 3 item 5: the build-time overlay is the only place updater/signing configuration enters the build.
// Contract: item5-contract.md section "Overlay".
const SCRIPT = fileURLToPath(new URL('../scripts/release/overlay.mjs', import.meta.url));
const { ENV, OverlayError, buildOverlay } = overlayLib;

// Public minisign-format fixture (random bytes, not a real key).
const PUBKEY = Buffer.from('untrusted comment: minisign public key: 0123456789ABCDEF\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\n').toString('base64');
const SECRET = 'SENTINEL-PRIVATE-KEY-d41d8cd98f00b204';
const SECRET_PW = 'SENTINEL-KEY-PASSWORD-9e107d9d372bb682';
const TOKEN = 'SENTINEL-GITHUB-TOKEN-1f3870be274f6c49';
const THUMB = '0123456789abcdef0123456789abcdef01234567';

const updaterEnv = (extra = {}) => ({
  [ENV.UPDATER_PUBKEY]: PUBKEY,
  [ENV.UPDATER_ENDPOINTS]: 'https://updates.example.com/jasonshell/{{target}}/{{current_version}}/latest.json',
  ...extra,
});

test('env names are the documented, frozen set', () => {
  assert.deepEqual({ ...ENV }, {
    UPDATER_PUBKEY: 'JASONSHELL_UPDATER_PUBKEY',
    UPDATER_ENDPOINTS: 'JASONSHELL_UPDATER_ENDPOINTS',
    SIGN_THUMBPRINT: 'JASONSHELL_SIGN_CERT_THUMBPRINT',
    SIGN_TIMESTAMP_URL: 'JASONSHELL_SIGN_TIMESTAMP_URL',
    SIGNING_PRIVATE_KEY: 'TAURI_SIGNING_PRIVATE_KEY',
  });
  assert.ok(Object.isFrozen(ENV));
});

test('no environment: unsigned, updater disabled, update artifacts off', () => {
  const { overlay, summary } = buildOverlay({});
  assert.deepEqual(overlay, { bundle: { createUpdaterArtifacts: false } });
  assert.deepEqual(summary, { signed: false, updater: 'disabled', updaterArtifacts: false, warnings: [] });
});

test('whitespace-only values count as unset', () => {
  const env = { [ENV.UPDATER_PUBKEY]: '  ', [ENV.UPDATER_ENDPOINTS]: '\t', [ENV.SIGN_THUMBPRINT]: ' ', [ENV.SIGN_TIMESTAMP_URL]: '' };
  assert.deepEqual(buildOverlay(env), buildOverlay({}));
});

test('secrets in the environment never reach the overlay or the summary', () => {
  const env = { [ENV.SIGNING_PRIVATE_KEY]: SECRET, TAURI_SIGNING_PRIVATE_KEY_PASSWORD: SECRET_PW, GITHUB_TOKEN: TOKEN, ...updaterEnv(), [ENV.SIGN_THUMBPRINT]: THUMB };
  const serialized = JSON.stringify(buildOverlay(env));
  for (const secret of [SECRET, SECRET_PW, TOKEN]) assert.ok(!serialized.includes(secret), 'secret leaked');
  const unconfigured = JSON.stringify(buildOverlay({ [ENV.SIGNING_PRIVATE_KEY]: SECRET, GITHUB_TOKEN: TOKEN }));
  assert.ok(!unconfigured.includes(SECRET) && !unconfigured.includes(TOKEN));
});

test('configured updater: public key and https endpoints only, passive install', () => {
  const { overlay, summary } = buildOverlay(updaterEnv({ [ENV.SIGNING_PRIVATE_KEY]: SECRET }));
  assert.deepEqual(overlay.plugins.updater, {
    pubkey: PUBKEY,
    endpoints: ['https://updates.example.com/jasonshell/{{target}}/{{current_version}}/latest.json'],
    windows: { installMode: 'passive' },
  });
  assert.equal(overlay.bundle.createUpdaterArtifacts, true);
  assert.deepEqual(summary, { signed: false, updater: 'configured', updaterArtifacts: true, warnings: [], endpointsSource: 'explicit' });
});

test('updater configured without the signing key: no update artifacts and a warning that names the variable only', () => {
  const { overlay, summary } = buildOverlay(updaterEnv());
  assert.equal(overlay.bundle.createUpdaterArtifacts, false);
  assert.equal(summary.updater, 'configured');
  assert.equal(summary.warnings.length, 1);
  assert.ok(summary.warnings[0].includes(ENV.SIGNING_PRIVATE_KEY));
});

test('multiple endpoints are split on commas, trimmed and kept in order (max 3)', () => {
  const three = 'https://a.example.com/x, https://b.example.com/y ,https://c.example.com/z';
  assert.deepEqual(buildOverlay(updaterEnv({ [ENV.UPDATER_ENDPOINTS]: three })).overlay.plugins.updater.endpoints, [
    'https://a.example.com/x', 'https://b.example.com/y', 'https://c.example.com/z',
  ]);
});

test('signing: thumbprint is normalised, digest defaults to sha256, summary reports signed', () => {
  const spaced = '01 23 45 67 89 ab cd ef 01 23 45 67 89 ab cd ef 01 23 45 67';
  const { overlay, summary } = buildOverlay({ [ENV.SIGN_THUMBPRINT]: spaced });
  assert.deepEqual(overlay.bundle.windows, { certificateThumbprint: THUMB.toUpperCase(), digestAlgorithm: 'sha256' });
  assert.equal(overlay.bundle.createUpdaterArtifacts, false);
  assert.equal(summary.signed, true);
  assert.equal(overlay.bundle.signCommand, undefined, 'a custom sign command is never generated');
});

test('signing with a timestamp server uses RFC 3161', () => {
  const { overlay } = buildOverlay({ [ENV.SIGN_THUMBPRINT]: THUMB, [ENV.SIGN_TIMESTAMP_URL]: 'https://timestamp.example.com/tsa' });
  assert.deepEqual(overlay.bundle.windows, {
    certificateThumbprint: THUMB.toUpperCase(), digestAlgorithm: 'sha256', timestampUrl: 'https://timestamp.example.com/tsa', tsp: true,
  });
});

test('a timestamp url without a certificate is rejected (nothing to timestamp)', () => {
  assert.throws(() => buildOverlay({ [ENV.SIGN_TIMESTAMP_URL]: 'https://timestamp.example.com/tsa' }), (error) => error instanceof OverlayError && error.code === 'incomplete-signing');
});

test('output is deterministic and the input is not mutated', () => {
  const a = { ...updaterEnv({ [ENV.SIGN_THUMBPRINT]: THUMB, [ENV.SIGNING_PRIVATE_KEY]: SECRET }) };
  const b = Object.fromEntries(Object.entries(a).reverse());
  const before = JSON.stringify(a);
  assert.equal(JSON.stringify(buildOverlay(a)), JSON.stringify(buildOverlay(b)));
  assert.equal(JSON.stringify(a), before);
});

const REJECTED = [
  ['insecure http endpoint', updaterEnv({ [ENV.UPDATER_ENDPOINTS]: 'http://updates.example.com/latest.json' }), 'insecure-endpoint', ENV.UPDATER_ENDPOINTS],
  ['ftp endpoint', updaterEnv({ [ENV.UPDATER_ENDPOINTS]: 'ftp://updates.example.com/latest.json' }), 'insecure-endpoint', ENV.UPDATER_ENDPOINTS],
  ['javascript endpoint', updaterEnv({ [ENV.UPDATER_ENDPOINTS]: 'javascript:alert(1)' }), 'insecure-endpoint', ENV.UPDATER_ENDPOINTS],
  ['not a url', updaterEnv({ [ENV.UPDATER_ENDPOINTS]: 'updates please' }), 'invalid-endpoint', ENV.UPDATER_ENDPOINTS],
  ['no host', updaterEnv({ [ENV.UPDATER_ENDPOINTS]: 'https:///latest.json' }), 'invalid-endpoint', ENV.UPDATER_ENDPOINTS],
  ['userinfo credentials', updaterEnv({ [ENV.UPDATER_ENDPOINTS]: 'https://user:SENTINEL-URL-PASSWORD@updates.example.com/x' }), 'invalid-endpoint', ENV.UPDATER_ENDPOINTS],
  ['fragment', updaterEnv({ [ENV.UPDATER_ENDPOINTS]: 'https://updates.example.com/x#frag' }), 'invalid-endpoint', ENV.UPDATER_ENDPOINTS],
  ['control character', updaterEnv({ [ENV.UPDATER_ENDPOINTS]: 'https://updates.example.com/x\u0007' }), 'invalid-endpoint', ENV.UPDATER_ENDPOINTS],
  ['one bad endpoint among good ones', updaterEnv({ [ENV.UPDATER_ENDPOINTS]: 'https://a.example.com/x,http://b.example.com/y' }), 'insecure-endpoint', ENV.UPDATER_ENDPOINTS],
  ['too many endpoints', updaterEnv({ [ENV.UPDATER_ENDPOINTS]: 'https://a.example.com/1,https://b.example.com/2,https://c.example.com/3,https://d.example.com/4' }), 'too-many-endpoints', ENV.UPDATER_ENDPOINTS],
  ['overlong endpoint', updaterEnv({ [ENV.UPDATER_ENDPOINTS]: `https://updates.example.com/${'a'.repeat(2100)}` }), 'invalid-endpoint', ENV.UPDATER_ENDPOINTS],
  ['pubkey without endpoints', { [ENV.UPDATER_PUBKEY]: PUBKEY }, 'incomplete-updater', ENV.UPDATER_ENDPOINTS],
  ['endpoints without pubkey', { [ENV.UPDATER_ENDPOINTS]: 'https://updates.example.com/x' }, 'incomplete-updater', ENV.UPDATER_PUBKEY],
  ['pubkey not base64', updaterEnv({ [ENV.UPDATER_PUBKEY]: 'not base64 !!!' }), 'invalid-pubkey', ENV.UPDATER_PUBKEY],
  ['pubkey is not a minisign public key', updaterEnv({ [ENV.UPDATER_PUBKEY]: Buffer.from('hello world').toString('base64') }), 'invalid-pubkey', ENV.UPDATER_PUBKEY],
  ['pubkey is a minisign SECRET key', updaterEnv({ [ENV.UPDATER_PUBKEY]: Buffer.from('untrusted comment: rsign encrypted secret key\nRWRTY0Iy\n').toString('base64') }), 'invalid-pubkey', ENV.UPDATER_PUBKEY],
  ['thumbprint wrong length', { [ENV.SIGN_THUMBPRINT]: 'ABCDEF' }, 'invalid-thumbprint', ENV.SIGN_THUMBPRINT],
  ['thumbprint not hex', { [ENV.SIGN_THUMBPRINT]: 'Z'.repeat(40) }, 'invalid-thumbprint', ENV.SIGN_THUMBPRINT],
  ['insecure timestamp url', { [ENV.SIGN_THUMBPRINT]: THUMB, [ENV.SIGN_TIMESTAMP_URL]: 'http://timestamp.example.com/tsa' }, 'invalid-timestamp-url', ENV.SIGN_TIMESTAMP_URL],
];

test('bad input is rejected with a code and the variable name, never the value', () => {
  for (const [name, env, code, field] of REJECTED) {
    assert.throws(() => buildOverlay(env), (error) => {
      assert.ok(error instanceof OverlayError, `${name}: OverlayError`);
      assert.equal(error.code, code, `${name}: code`);
      assert.equal(error.field, field, `${name}: field`);
      assert.ok(error.message.includes(field), `${name}: message names the variable`);
      for (const value of Object.values(env)) assert.ok(value.length < 4 || !error.message.includes(value), `${name}: message must not echo a value`);
      assert.ok(!error.message.includes('SENTINEL-URL-PASSWORD'), `${name}: userinfo not echoed`);
      return true;
    }, name);
  }
});

test('validateEndpoint classifies single urls (same rules as the Rust updater config)', () => {
  assert.deepEqual(overlayLib.validateEndpoint('https://updates.example.com/a/b.json'), { ok: true });
  assert.deepEqual(overlayLib.validateEndpoint('http://updates.example.com/a'), { ok: false, code: 'insecure-endpoint' });
  assert.deepEqual(overlayLib.validateEndpoint('https://u:p@updates.example.com/a'), { ok: false, code: 'invalid-endpoint' });
});

const run = (args, env) => spawnSync(process.execPath, [SCRIPT, ...args], {
  encoding: 'utf8',
  env: { SystemRoot: process.env.SystemRoot, PATH: process.env.PATH, ...env },
});

test('cli: writes the overlay file, prints a secret-free summary, exits 0', () => {
  const dir = mkdtempSync(join(tmpdir(), 'overlay-cli-'));
  try {
    const out = join(dir, 'overlay.json');
    const env = { ...updaterEnv({ [ENV.SIGNING_PRIVATE_KEY]: SECRET, GITHUB_TOKEN: TOKEN, TAURI_SIGNING_PRIVATE_KEY_PASSWORD: SECRET_PW }) };
    const result = run(['--out', out], env);
    assert.equal(result.status, 0, result.stderr);
    assert.deepEqual(JSON.parse(readFileSync(out, 'utf8')), buildOverlay(env).overlay);
    for (const secret of [SECRET, SECRET_PW, TOKEN]) assert.ok(!(result.stdout + result.stderr).includes(secret));
    assert.ok(!readFileSync(out, 'utf8').includes(SECRET));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('cli: invalid input exits 2, writes nothing and never echoes values', () => {
  const dir = mkdtempSync(join(tmpdir(), 'overlay-cli-'));
  try {
    const out = join(dir, 'overlay.json');
    const result = run(['--out', out], { [ENV.UPDATER_PUBKEY]: PUBKEY, [ENV.UPDATER_ENDPOINTS]: 'http://user:SENTINEL-URL-PASSWORD@updates.example.com/x', [ENV.SIGNING_PRIVATE_KEY]: SECRET });
    assert.equal(result.status, 2);
    assert.ok(!existsSync(out), 'no partial overlay on failure');
    const output = result.stdout + result.stderr;
    assert.ok(output.includes(ENV.UPDATER_ENDPOINTS));
    for (const secret of ['SENTINEL-URL-PASSWORD', SECRET]) assert.ok(!output.includes(secret));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('cli: missing --out is a usage error', () => {
  const result = run([], {});
  assert.equal(result.status, 2);
});

// Shared with src-tauri/tests/updater_machine.rs (same vectors): a minisign public key file is an "untrusted comment:" line
// plus a 56 character base64 line that decodes to 42 bytes: "Ed" (algorithm) + 8 byte key id + 32 byte key.
const keyFile = (line, comment = 'untrusted comment: minisign public key: 0123456789ABCDEF') => Buffer.from(`${comment}\n${line}\n`).toString('base64');
const keyLine = (bytes) => Buffer.from(bytes).toString('base64');
const ED = [0x45, 0x64];

test('pubkey rule: exact minisign public key shape (same vectors as the Rust updater)', () => {
  const body = (length, prefix = ED) => [...prefix, ...Array.from({ length }, (_, index) => (index * 7 + 3) % 256)];
  const rejected = {
    'key line decodes to 41 bytes': keyFile(keyLine(body(39))),
    'key line decodes to 43 bytes': keyFile(keyLine(body(41))),
    'wrong algorithm bytes': keyFile(keyLine(body(40, [0x58, 0x64]))),
    'key line missing': Buffer.from('untrusted comment: minisign public key: 0123456789ABCDEF\n').toString('base64'),
    'comment missing': Buffer.from(`${keyLine(body(40))}\n`).toString('base64'),
    'secret key comment': keyFile(keyLine(body(40)), 'untrusted comment: rsign encrypted SECRET key'),
    'key line not base64': keyFile('!'.repeat(56)),
  };
  assert.doesNotThrow(() => buildOverlay(updaterEnv({ [ENV.UPDATER_PUBKEY]: keyFile(keyLine(body(40))) })));
  for (const [name, pubkey] of Object.entries(rejected)) {
    assert.throws(() => buildOverlay(updaterEnv({ [ENV.UPDATER_PUBKEY]: pubkey })), (error) => error instanceof OverlayError && error.code === 'invalid-pubkey', name);
  }
});
