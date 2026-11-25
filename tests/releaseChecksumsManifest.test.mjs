import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import test from 'node:test';
import * as checksums from '../scripts/release/checksums.mjs';

// Tier 3 item 5: checksums and the release manifest must be byte-for-byte deterministic so a rebuilt artifact set can
// be compared and a verifier (`sha256sum -c`) works on the published SHA256SUMS.txt.
const HEX_A = 'a'.repeat(64);
const HEX_B = 'b'.repeat(64);
const COMMIT = 'c0ffee'.repeat(6) + 'c0ff';

test('sha256Hex hashes strings and buffers identically to node:crypto', () => {
  const data = Buffer.from('JasonShell');
  assert.equal(checksums.sha256Hex(data), createHash('sha256').update(data).digest('hex'));
  assert.equal(checksums.sha256Hex('JasonShell'), checksums.sha256Hex(data));
});

test('SHA256SUMS text: sorted by name, two-space sha256sum format, LF, trailing newline', () => {
  const text = checksums.buildChecksums([
    { name: 'b-setup.exe', sha256: HEX_B },
    { name: 'a-manifest.json', sha256: HEX_A },
  ]);
  assert.equal(text, `${HEX_A}  a-manifest.json\n${HEX_B}  b-setup.exe\n`);
});

test('SHA256SUMS ordering is independent of input order and of locale', () => {
  const entries = [{ name: 'Z.exe', sha256: HEX_A }, { name: 'a.exe', sha256: HEX_B }, { name: 'B.exe', sha256: HEX_A }];
  const forward = checksums.buildChecksums(entries);
  assert.equal(forward, checksums.buildChecksums([...entries].reverse()));
  assert.deepEqual(forward.trimEnd().split('\n').map((line) => line.slice(66)), ['B.exe', 'Z.exe', 'a.exe'], 'code point order, uppercase first');
});

test('round trip through parseChecksums', () => {
  const entries = [{ name: 'a.exe', sha256: HEX_A }, { name: 'b.exe', sha256: HEX_B }];
  assert.deepEqual(checksums.parseChecksums(checksums.buildChecksums(entries)), entries);
});

test('invalid entries are rejected rather than written', () => {
  const bad = [
    [],
    [{ name: 'a.exe', sha256: 'abc' }],
    [{ name: 'a.exe', sha256: HEX_A.toUpperCase() }],
    [{ name: '../a.exe', sha256: HEX_A }],
    [{ name: 'dir/a.exe', sha256: HEX_A }],
    [{ name: 'dir\\a.exe', sha256: HEX_A }],
    [{ name: '*a.exe', sha256: HEX_A }],
    [{ name: 'a\n.exe', sha256: HEX_A }],
    [{ name: '', sha256: HEX_A }],
    [{ name: 'a.exe', sha256: HEX_A }, { name: 'a.exe', sha256: HEX_B }],
  ];
  for (const entries of bad) assert.throws(() => checksums.buildChecksums(entries), Error, JSON.stringify(entries));
});

test('parseChecksums rejects malformed lines', () => {
  for (const text of [`${HEX_A} a.exe\n`, `${HEX_A}  a.exe\r\n`, 'garbage\n', `${HEX_A}  a.exe`]) {
    assert.throws(() => checksums.parseChecksums(text), Error, JSON.stringify(text));
  }
});

test('installer file name follows the Tauri NSIS convention', () => {
  assert.equal(checksums.expectedInstallerName('JasonShell', '0.1.0'), 'JasonShell_0.1.0_x64-setup.exe');
  assert.equal(checksums.expectedInstallerName('JasonShell', '1.0.0-rc.1'), 'JasonShell_1.0.0-rc.1_x64-setup.exe');
});

const manifestInput = (overrides = {}) => ({
  version: '0.1.0',
  commit: COMMIT,
  signed: false,
  updater: 'disabled',
  files: [{ name: 'b.exe', sha256: HEX_B, size: 20 }, { name: 'a.exe', sha256: HEX_A, size: 10 }],
  ...overrides,
});

test('manifest has fixed key order and sorted files; renders identically for any input order', () => {
  const manifest = checksums.buildManifest(manifestInput());
  assert.deepEqual(Object.keys(manifest), ['schema', 'product', 'version', 'commit', 'signed', 'updater', 'files']);
  assert.equal(manifest.schema, 1);
  assert.equal(manifest.product, 'JasonShell');
  assert.deepEqual(manifest.files.map((file) => file.name), ['a.exe', 'b.exe']);
  assert.deepEqual(Object.keys(manifest.files[0]), ['name', 'sha256', 'size']);
  const reversed = checksums.buildManifest(manifestInput({ files: [...manifestInput().files].reverse() }));
  assert.equal(checksums.renderManifest(manifest), checksums.renderManifest(reversed));
});

test('manifest rendering is 2-space JSON with LF and a trailing newline', () => {
  const text = checksums.renderManifest(checksums.buildManifest(manifestInput()));
  assert.ok(text.endsWith('}\n'));
  assert.ok(!text.includes('\r'));
  assert.ok(text.startsWith('{\n  "schema": 1,\n  "product": "JasonShell",\n'));
  assert.deepEqual(JSON.parse(text), checksums.buildManifest(manifestInput()));
});

test('manifest carries no timestamp unless one is passed in, and then places it before files', () => {
  assert.ok(!('builtAt' in checksums.buildManifest(manifestInput())));
  const stamped = checksums.buildManifest(manifestInput({ builtAt: '2026-01-02T03:04:05Z' }));
  assert.deepEqual(Object.keys(stamped), ['schema', 'product', 'version', 'commit', 'signed', 'updater', 'builtAt', 'files']);
});

test('manifest reports truthful signing and updater state and rejects invented values', () => {
  assert.equal(checksums.buildManifest(manifestInput({ signed: true, updater: 'configured' })).signed, true);
  for (const overrides of [
    { version: '1.2' }, { version: 'v1.2.3' }, { commit: 'abc' }, { commit: 'Z'.repeat(40) }, { signed: 'yes' }, { updater: 'maybe' },
    { files: [] }, { files: [{ name: 'a.exe', sha256: HEX_A, size: -1 }] }, { files: [{ name: 'a.exe', sha256: HEX_A, size: 1.5 }] },
    { builtAt: 'yesterday' }, { builtAt: '2026-01-02T03:04:05+02:00' },
  ]) assert.throws(() => checksums.buildManifest(manifestInput(overrides)), Error, JSON.stringify(overrides));
});

test('manifest never contains host paths, user names or environment values', () => {
  const text = checksums.renderManifest(checksums.buildManifest(manifestInput()));
  assert.ok(!/[A-Za-z]:[\\/]/.test(text) && !text.includes('Users'), 'no absolute paths');
});
