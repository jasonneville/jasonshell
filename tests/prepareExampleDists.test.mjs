import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, readFileSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { EXAMPLE_DISTS, prepareExampleDists } from '../scripts/prepare-example-dists.mjs';

test('clean checkout gets placeholder example dists; real builds are never overwritten; idempotent', () => {
  const dir = mkdtempSync(join(tmpdir(), 'dists-'));
  try {
    mkdirSync(join(dir, EXAMPLE_DISTS[0]));
    writeFileSync(join(dir, EXAMPLE_DISTS[0], 'index.html'), 'REAL BUILD');
    assert.deepEqual(prepareExampleDists(dir), [EXAMPLE_DISTS[1]]);
    assert.equal(readFileSync(join(dir, EXAMPLE_DISTS[0], 'index.html'), 'utf8'), 'REAL BUILD');
    assert.ok(existsSync(join(dir, EXAMPLE_DISTS[1], 'index.html')));
    assert.deepEqual(prepareExampleDists(dir), []);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test('every example tauri.conf.json frontendDist is covered by the prep script and wired before cargo commands', () => {
  const read = (p) => readFileSync(new URL(`../${p}`, import.meta.url), 'utf8');
  for (const example of ['text-probe', 'p03-experiment']) {
    const dist = JSON.parse(read(`src-tauri/examples/${example}/tauri.conf.json`)).build.frontendDist.replace(/^(\.\.\/)+/, '');
    assert.ok(EXAMPLE_DISTS.includes(dist), `${example} needs ${dist} prepared`);
  }
  const scripts = JSON.parse(read('package.json')).scripts;
  for (const name of ['precargo:check', 'precargo:test', 'precargo:clippy']) assert.match(scripts[name], /prepare-example-dists\.mjs/);
});
