import assert from 'node:assert/strict';
import test from 'node:test';
import { CONSENT, LANES, describeLanes, planLane } from '../scripts/run-native-tests.mjs';

test('default invocation documents every lane without running anything', () => {
  const text = describeLanes();
  for (const name of Object.keys(LANES)) assert.ok(text.includes(name));
  assert.ok(text.includes(CONSENT.variable));
});

test('a lane plan needs consent, refuses CI and unknown lanes, and sets only that lane\'s flags', () => {
  assert.throws(() => planLane('acl', {}), /JASONSHELL_NATIVE_TESTS_CONSENT/);
  assert.throws(() => planLane('acl', { [CONSENT.variable]: CONSENT.value, CI: 'true' }), /never run in CI/);
  assert.throws(() => planLane('nope', { [CONSENT.variable]: CONSENT.value }), /Unknown lane/);
  const plan = planLane('acl', { [CONSENT.variable]: CONSENT.value });
  assert.equal(plan.env.JASONSHELL_ACL_NATIVE_TESTS, '1');
  assert.equal(plan.env.JASONSHELL_SNIP_CLIPBOARD_TESTS, undefined);
  assert.deepEqual(plan.args.slice(0, 5), ['test', '--manifest-path', 'src-tauri/Cargo.toml', '--test', 'shell_acl_native_ipc']);
  assert.ok(plan.args.includes('--ignored'));
});

test('every cargo lane targets an integration test file that exists', async () => {
  const { existsSync } = await import('node:fs');
  for (const [name, lane] of Object.entries(LANES)) {
    if (lane.command !== 'cargo') continue;
    const target = lane.args[lane.args.indexOf('--test') + 1];
    assert.ok(existsSync(new URL(`../src-tauri/tests/${target}.rs`, import.meta.url)), `${name}: ${target}.rs missing`);
  }
});
