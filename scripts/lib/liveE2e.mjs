// Live WebView2 CDP harness logic (consent-gated). Everything with side effects is injected so the gating,
// launch plan and cleanup ordering are unit-tested with fakes (tests/liveE2eHarness.test.mjs). The live run
// itself needs explicit human consent and is NEVER executed by validation or CI.
//
// TRUTH ABOUT ISOLATION: the shell resolves its data/settings locations with Windows known-folder APIs (Tauri
// app_local_data_dir), which environment overrides do not redirect. A live run therefore READS AND WRITES THE REAL
// USER PROFILE (settings, pins, Explorer recovery state). Until the shell supports an explicit
// JASONSHELL_DATA_DIR override, this harness fails closed unless JASONSHELL_LIVE_E2E_REAL_PROFILE is also set.
import { createServer } from 'node:net';

export const CONSENT_VALUE = 'I_UNDERSTAND';
export const SHELL_IMAGE_NAME = 'jason-shell.exe';
export const REAL_PROFILE_WARNING = 'The live run launches the real shell against your REAL profile (settings, pins, Explorer taskbar suppression/recovery state); nothing is isolated.';

export class LiveE2eRefusal extends Error {
  constructor(message) {
    super(message);
    this.name = 'LiveE2eRefusal';
  }
}

/** Hard consent gate: both consent variables AND not a CI environment. */
export function assertConsent(env = process.env) {
  if (env.CI || env.GITHUB_ACTIONS || env.TF_BUILD) {
    throw new LiveE2eRefusal('This opt-in lane never runs in CI.');
  }
  if (env.JASONSHELL_LIVE_E2E_CONSENT !== CONSENT_VALUE) {
    throw new LiveE2eRefusal(`Live shell E2E launches the real shell (AppBar, taskbar suppression, global hotkeys). Set JASONSHELL_LIVE_E2E_CONSENT=${CONSENT_VALUE} to confirm.`);
  }
  if (env.JASONSHELL_LIVE_E2E_REAL_PROFILE !== CONSENT_VALUE) {
    throw new LiveE2eRefusal(`${REAL_PROFILE_WARNING} Set JASONSHELL_LIVE_E2E_REAL_PROFILE=${CONSENT_VALUE} to accept that.`);
  }
}

/** Refuses when any jason-shell.exe is already running; fails closed when the process list cannot be read. */
export async function assertNoRunningShell(listImageNames) {
  let names;
  try {
    names = await listImageNames();
  } catch (error) {
    throw new LiveE2eRefusal(`Cannot verify that no ${SHELL_IMAGE_NAME} is running (${error.message}); refusing.`);
  }
  const running = names.filter((name) => name.toLowerCase() === SHELL_IMAGE_NAME);
  if (running.length) {
    throw new LiveE2eRefusal(`${running.length} ${SHELL_IMAGE_NAME} process(es) already running; refusing to start a second shell instance.`);
  }
}

export async function findFreePort() {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });
}

/** Launch plan: the CDP port is passed through the WebView2 browser-arguments env var. No data isolation (see header). */
export function buildLaunchPlan({ exePath, port, baseEnv = process.env }) {
  if (!exePath || !/jason-shell\.exe$/i.test(exePath)) throw new LiveE2eRefusal(`--exe must point at ${SHELL_IMAGE_NAME}, got: ${exePath}`);
  if (!Number.isInteger(port) || port < 1024 || port > 65535) throw new LiveE2eRefusal(`Invalid CDP port: ${port}`);
  const env = { ...baseEnv };
  env.WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = `--remote-debugging-port=${port}`;
  delete env.JASONSHELL_LIVE_E2E_CONSENT;
  delete env.JASONSHELL_LIVE_E2E_REAL_PROFILE;
  return { command: exePath, args: [], env, endpoint: `http://127.0.0.1:${port}` };
}

const labelOf = (page) => page.evaluate('window.__TAURI_INTERNALS__?.metadata?.currentWindow?.label ?? null').catch(() => null);

export const GOLDEN_JOURNEYS = {
  'shell-boots': async ({ pages, waitFor }) => {
    const labels = await waitFor(async () => {
      const found = [];
      for (const page of pages()) {
        const label = await labelOf(page);
        if (label) found.push(label);
      }
      return found.includes('top-bar') ? found : null;
    }, 'top-bar window to appear');
    if (!labels.includes('top-bar')) throw new Error(`top-bar window missing, saw: ${labels.join(', ')}`);
  },
  'hotkey-status-readonly': async ({ pages, waitFor }) => {
    const status = await waitFor(async () => {
      for (const page of pages()) {
        if ((await labelOf(page)) === 'top-bar') return page.evaluate("window.__TAURI_INTERNALS__.invoke('get_standard_hotkey_status')");
      }
      return null;
    }, 'top-bar hotkey status');
    if (!Array.isArray(status?.bindings) || status.bindings.length !== 8) throw new Error(`expected 8 hotkey bindings, got ${JSON.stringify(status)}`);
  },
};

/**
 * Graceful shutdown first (the Settings window's `request_shell_exit` over CDP), wait for the process to exit,
 * and only then force-kill OUR pid tree. A failed kill is an error, not silently ignored.
 */
export async function shutdownShell({ pages, child, deps, events, graceMs = 20_000 }) {
  try {
    const candidates = [];
    for (const page of pages()) candidates.push({ page, label: await labelOf(page) });
    const target = candidates.find((candidate) => candidate.label === 'settings-panel') ?? candidates.find((candidate) => candidate.label);
    if (target) {
      events.push('graceful-requested');
      await target.page.evaluate("window.__TAURI_INTERNALS__.invoke('request_shell_exit')").catch(() => undefined);
    }
  } catch { /* fall through to waiting/killing */ }
  const exited = await deps.waitForExit(child, graceMs);
  events.push(exited ? 'exited-gracefully' : 'graceful-timeout');
  if (!exited) {
    const killed = await deps.killTree(child.pid);
    events.push('killed');
    if (killed === false) throw new Error(`taskkill failed for pid ${child.pid}; the shell may still be running`);
  }
  return exited;
}

/**
 * Runs the live journeys. Cleanup (graceful exit, wait, taskkill of OUR pid only, close CDP) runs in `finally`.
 * Every side effect is injected via `deps`.
 */
export async function runLive(options, deps) {
  const { exePath, journeys = Object.keys(GOLDEN_JOURNEYS), env = process.env, timeoutMs = 45_000 } = options;
  assertConsent(env);
  for (const name of journeys) if (!GOLDEN_JOURNEYS[name]) throw new LiveE2eRefusal(`Unknown journey: ${name}`);
  await assertNoRunningShell(deps.listImageNames);
  const port = options.port ?? await deps.findFreePort();
  const plan = buildLaunchPlan({ exePath, port, baseEnv: env });
  const events = [];
  let child = null;
  let connection = null;
  const results = [];
  try {
    child = deps.spawnShell(plan.command, plan.args, { env: plan.env, stdio: 'ignore', windowsHide: false });
    events.push('spawned');
    const waitFor = async (probe, label) => {
      const deadline = Date.now() + timeoutMs;
      for (;;) {
        const value = await probe();
        if (value) return value;
        if (Date.now() > deadline) throw new Error(`Timed out waiting for ${label}`);
        await deps.sleep(250);
      }
    };
    connection = await waitFor(() => deps.connectCdp(plan.endpoint).catch(() => null), 'WebView2 CDP endpoint');
    events.push('connected');
    // Identity check: the debugging port must be owned by the process tree we started, not by something else.
    if (deps.verifyEndpointOwner && !(await deps.verifyEndpointOwner(port, child.pid))) {
      throw new LiveE2eRefusal(`CDP port ${port} is not owned by the spawned shell process tree; refusing to drive it.`);
    }
    const pages = () => connection.contexts().flatMap((context) => context.pages());
    for (const name of journeys) {
      try {
        await GOLDEN_JOURNEYS[name]({ pages, waitFor });
        results.push({ name, ok: true });
      } catch (error) {
        results.push({ name, ok: false, error: String(error.message ?? error) });
      }
    }
    return results;
  } finally {
    try {
      if (child) {
        const pages = connection ? () => connection.contexts().flatMap((context) => context.pages()) : () => [];
        await shutdownShell({ pages, child, deps, events });
      }
    } finally {
      try { await connection?.close(); events.push('cdp-closed'); } catch { /* connection already gone */ }
      deps.onCleanup?.(events);
    }
  }
}

/** Real dependencies (live use only). */
export async function realDeps() {
  const { spawn, spawnSync } = await import('node:child_process');
  const { chromium } = await import('playwright-core');
  return {
    listImageNames: async () => {
      const result = spawnSync('tasklist', ['/FO', 'CSV', '/NH'], { encoding: 'utf8', windowsHide: true });
      if (result.error || result.status !== 0) throw new Error(result.error?.message ?? `tasklist exited ${result.status}`);
      return result.stdout.split(/\r?\n/).map((line) => line.split('","')[0]?.replace(/^"/, '')).filter(Boolean);
    },
    findFreePort,
    // Listener PIDs of the port (netstat) must be the spawned pid or one of its descendants (WebView2 children).
    verifyEndpointOwner: async (port, rootPid) => {
      const lines = (text) => (text ?? '').split(/\r?\n/).filter(Boolean);
      const net = spawnSync('netstat', ['-ano', '-p', 'tcp'], { encoding: 'utf8', windowsHide: true });
      const listeners = new Set(lines(net.stdout).filter((line) => line.includes(`127.0.0.1:${port}`) && /LISTENING/.test(line)).map((line) => Number(line.trim().split(/\s+/).pop())));
      if (!listeners.size) return false;
      const ps = spawnSync('powershell', ['-NoProfile', '-Command', 'Get-CimInstance Win32_Process | ForEach-Object { "$($_.ProcessId),$($_.ParentProcessId)" }'], { encoding: 'utf8', windowsHide: true });
      const parent = new Map(lines(ps.stdout).map((row) => row.split(',').map(Number)).map(([pid, ppid]) => [pid, ppid]));
      const inTree = (pid) => { for (let hops = 0; pid && hops < 32; hops += 1) { if (pid === rootPid) return true; pid = parent.get(pid); } return false; };
      return [...listeners].some(inTree);
    },
    spawnShell: (command, args, options) => spawn(command, args, options),
    connectCdp: (endpoint) => chromium.connectOverCDP(endpoint),
    waitForExit: (child, ms) => new Promise((resolve) => {
      if (child.exitCode !== null) return resolve(true);
      const timer = setTimeout(() => resolve(false), ms);
      child.once('exit', () => { clearTimeout(timer); resolve(true); });
    }),
    // Only the process tree we started (by PID); never an image-name kill, so the user's shell is untouchable.
    killTree: async (pid) => {
      if (!pid) return false;
      const result = spawnSync('taskkill', ['/PID', String(pid), '/T', '/F'], { windowsHide: true });
      return result.status === 0 || result.status === 128; // 128: process already gone
    },
    sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
  };
}
