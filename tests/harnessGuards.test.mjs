import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fragmentClassifications, readFragments, renderFragments } from '../scripts/generate-text-test-ledger.mjs';
import { CONSENT_VALUE, LiveE2eRefusal, runLive } from '../scripts/lib/liveE2e.mjs';
import { runRatchetCli } from './support/textRatchet.mjs';

const consentEnv = { JASONSHELL_LIVE_E2E_CONSENT: CONSENT_VALUE, JASONSHELL_LIVE_E2E_REAL_PROFILE: CONSENT_VALUE };

function deps(owner) {
  const log = [];
  return {
    log,
    listImageNames: async () => [],
    findFreePort: async () => 40555,
    spawnShell: () => ({ pid: 77 }),
    connectCdp: async () => ({ contexts: () => [], close: async () => log.push('close-cdp') }),
    verifyEndpointOwner: async (port, pid) => { log.push(['owner', port, pid]); return owner; },
    waitForExit: async () => true,
    killTree: async () => { log.push('kill'); return true; },
    sleep: async () => {},
  };
}

test('the CDP endpoint must belong to the spawned process tree, otherwise the run is refused and cleaned up', async () => {
  const foreign = deps(false);
  await assert.rejects(runLive({ exePath: 'C:/x/jason-shell.exe', env: consentEnv, journeys: [] }, foreign), LiveE2eRefusal);
  assert.deepEqual(foreign.log[0], ['owner', 40555, 77]);
  assert.ok(foreign.log.includes('close-cdp'));
  const ours = deps(true);
  assert.deepEqual(await runLive({ exePath: 'C:/x/jason-shell.exe', env: consentEnv, journeys: [] }, ours), []);
});

test('ratchet --init refuses to overwrite an existing baseline unless --force', () => {
  const lines = [];
  assert.equal(runRatchetCli(['--init'], (line) => lines.push(line)), 1);
  assert.match(lines.join('\n'), /baseline already exists/);
});

test('ledger fragments are merged in name order, README excluded, and may reclassify test files', () => {
  const dir = mkdtempSync(join(tmpdir(), 'frags-'));
  try {
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, 'README.md'), 'ignored');
    writeFileSync(join(dir, 'b-topic.md'), '| old | new |\n<!-- classify: x.test.mjs | behaviour | converted -->\n');
    writeFileSync(join(dir, 'a-topic.md'), 'first');
    const fragments = readFragments(dir);
    assert.deepEqual(fragments.map((f) => f.name), ['a-topic.md', 'b-topic.md']);
    assert.deepEqual(fragmentClassifications(fragments), { 'x.test.mjs': ['behaviour', 'converted'] });
    const rendered = renderFragments(fragments);
    assert.ok(rendered.indexOf('### a-topic.md') < rendered.indexOf('### b-topic.md'));
    assert.ok(!rendered.includes('ignored'));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
