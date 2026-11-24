import assert from 'node:assert/strict';
import test from 'node:test';
import { parseArgs } from '../scripts/e2e-live.mjs';
import { CONSENT_VALUE, LiveE2eRefusal, assertConsent, assertNoRunningShell, buildLaunchPlan, findFreePort, runLive } from '../scripts/lib/liveE2e.mjs';

const consentEnv = { JASONSHELL_LIVE_E2E_CONSENT: CONSENT_VALUE, JASONSHELL_LIVE_E2E_REAL_PROFILE: CONSENT_VALUE };

function fakeDeps({ running = [], connectFails = 0, label = 'top-bar', exits = true, killOk = true, tasklistFails = false } = {}) {
  const log = [];
  let connectAttempts = 0;
  const page = {
    evaluate: async (source) => {
      const text = String(source);
      if (text.includes('request_shell_exit')) { log.push(['graceful-invoke']); return undefined; }
      return text.includes('currentWindow') ? label : { bindings: Array.from({ length: 8 }) };
    },
  };
  return {
    log,
    listImageNames: async () => { if (tasklistFails) throw new Error('tasklist exited 1'); return running; },
    findFreePort: async () => 40123,
    spawnShell: (command, args, options) => { log.push(['spawn', command, args, options]); return { pid: 4242 }; },
    connectCdp: async (endpoint) => {
      log.push(['connect', endpoint]);
      if (connectAttempts++ < connectFails) throw new Error('not ready');
      return { contexts: () => [{ pages: () => [page] }], close: async () => log.push(['close-cdp']) };
    },
    waitForExit: async () => { log.push(['wait-exit']); return exits; },
    killTree: async (pid) => { log.push(['kill', pid]); return killOk; },
    sleep: async () => {},
  };
}

test('consent gate needs BOTH consent variables (real-profile acknowledgement) and refuses in CI', () => {
  assert.throws(() => assertConsent({}), LiveE2eRefusal);
  assert.throws(() => assertConsent({ JASONSHELL_LIVE_E2E_CONSENT: CONSENT_VALUE }), /REAL profile/);
  assert.throws(() => assertConsent({ JASONSHELL_LIVE_E2E_REAL_PROFILE: CONSENT_VALUE }), LiveE2eRefusal);
  assert.doesNotThrow(() => assertConsent(consentEnv));
  for (const ci of ['CI', 'GITHUB_ACTIONS', 'TF_BUILD']) assert.throws(() => assertConsent({ ...consentEnv, [ci]: 'true' }), /never runs in CI/);
});

test('refuses when a jason-shell.exe runs (case-insensitive) and fails closed when the process list is unreadable', async () => {
  await assert.rejects(assertNoRunningShell(async () => ['explorer.exe', 'Jason-Shell.EXE']), /already running/);
  await assert.doesNotReject(assertNoRunningShell(async () => ['explorer.exe']));
  await assert.rejects(assertNoRunningShell(async () => { throw new Error('tasklist exited 1'); }), /Cannot verify/);
});

test('launch plan passes only the CDP port, claims no isolation and strips the consent variables', () => {
  const plan = buildLaunchPlan({ exePath: 'C:/x/jason-shell.exe', port: 40123, baseEnv: { ...consentEnv, PATH: 'p', APPDATA: 'C:/real', LOCALAPPDATA: 'C:/real/local' } });
  assert.equal(plan.env.WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS, '--remote-debugging-port=40123');
  assert.equal(plan.env.APPDATA, 'C:/real');
  assert.equal(plan.env.LOCALAPPDATA, 'C:/real/local');
  assert.equal(plan.env.WEBVIEW2_USER_DATA_FOLDER, undefined);
  assert.equal(plan.env.JASONSHELL_LIVE_E2E_CONSENT, undefined);
  assert.equal(plan.env.JASONSHELL_LIVE_E2E_REAL_PROFILE, undefined);
  assert.throws(() => buildLaunchPlan({ exePath: 'C:/x/other.exe', port: 40123 }), /jason-shell\.exe/);
  assert.throws(() => buildLaunchPlan({ exePath: 'C:/x/jason-shell.exe', port: 80 }), /Invalid CDP port/);
});

test('a free CDP port is chosen at random instead of a fixed one', async () => {
  const [a, b] = [await findFreePort(), await findFreePort()];
  assert.ok(a >= 1024 && b >= 1024);
});

test('argument parser accepts exe, port and journeys and rejects unknown flags', () => {
  assert.deepEqual(parseArgs(['--exe', 'a.exe', '--port', '9444', '--journey', 'shell-boots']), { exePath: 'a.exe', port: 9444, journeys: ['shell-boots'] });
  assert.throws(() => parseArgs(['--wat']), LiveE2eRefusal);
});

test('nothing is spawned without consent, with a running shell, with an unreadable process list or an unknown journey', async () => {
  const cases = [
    [fakeDeps(), {}, LiveE2eRefusal],
    [fakeDeps({ running: ['jason-shell.exe'] }), consentEnv, /already running/],
    [fakeDeps({ tasklistFails: true }), consentEnv, /Cannot verify/],
    [fakeDeps(), consentEnv, /Unknown journey/, ['nope']],
  ];
  for (const [deps, env, expected, journeys] of cases) {
    await assert.rejects(runLive({ exePath: 'C:/x/jason-shell.exe', env, journeys }, deps), expected);
    assert.equal(deps.log.some(([kind]) => kind === 'spawn'), false);
  }
});

test('success path: connects with retries, runs journeys, then graceful exit -> wait -> (no kill when it exited) -> close CDP', async () => {
  const deps = fakeDeps({ connectFails: 2 });
  const results = await runLive({ exePath: 'C:/x/jason-shell.exe', env: consentEnv }, deps);
  assert.deepEqual(results.map((r) => [r.name, r.ok]), [['shell-boots', true], ['hotkey-status-readonly', true]]);
  assert.equal(deps.log.filter(([kind]) => kind === 'connect').length, 3);
  assert.equal(deps.log.find(([kind]) => kind === 'connect')[1], 'http://127.0.0.1:40123');
  const order = deps.log.map(([kind]) => kind).filter((kind) => ['graceful-invoke', 'wait-exit', 'kill', 'close-cdp'].includes(kind));
  assert.deepEqual(order, ['graceful-invoke', 'wait-exit', 'close-cdp']);
});

test('when the graceful exit times out, only our pid is killed afterwards, in order graceful -> wait -> kill', async () => {
  const deps = fakeDeps({ exits: false });
  await runLive({ exePath: 'C:/x/jason-shell.exe', env: consentEnv }, deps);
  const order = deps.log.map(([kind]) => kind).filter((kind) => ['graceful-invoke', 'wait-exit', 'kill', 'close-cdp'].includes(kind));
  assert.deepEqual(order, ['graceful-invoke', 'wait-exit', 'kill', 'close-cdp']);
  assert.deepEqual(deps.log.find(([kind]) => kind === 'kill'), ['kill', 4242]);
});

test('a failed taskkill is reported, and CDP is still closed', async () => {
  const deps = fakeDeps({ exits: false, killOk: false });
  await assert.rejects(runLive({ exePath: 'C:/x/jason-shell.exe', env: consentEnv }, deps), /taskkill failed/);
  assert.ok(deps.log.some(([kind]) => kind === 'close-cdp'));
});

test('cleanup still kills our pid when the CDP endpoint never appears', async () => {
  const deps = fakeDeps({ connectFails: 10_000, exits: false });
  const realNow = Date.now;
  let tick = 0;
  Date.now = () => (tick += 60_000);
  try {
    await assert.rejects(runLive({ exePath: 'C:/x/jason-shell.exe', env: consentEnv, timeoutMs: 1000 }, deps), /Timed out/);
  } finally {
    Date.now = realNow;
  }
  assert.ok(deps.log.some(([kind]) => kind === 'kill'));
  assert.equal(deps.log.some(([kind]) => kind === 'graceful-invoke'), false, 'no page to ask for a graceful exit');
});
