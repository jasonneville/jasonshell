// Drives the hidden-window memory harness (src-tauri/examples/window_memory_harness.rs) for the Tier 3 lazy-window
// measurement. Isolation: each run is a fresh standalone harness process with its own temp WebView2 user-data dir;
// it never starts jason-shell.exe, never touches the shell's profile and kills nothing but its own child on timeout.
//
//   npm run build                                   # the harness embeds ../dist
//   cargo build --manifest-path src-tauri/Cargo.toml --features tauri/custom-protocol --example window_memory_harness
//   (custom-protocol is required: a dev build points windows at devUrl, not at the embedded dist)
//   node scripts/perf-window-memory.mjs [--reps 3] [--exe <path>] [--out <json>] [--only <scenario-name>,...]
//                                       [--set-invisible] [--memory-target low|normal] [--renderer-limits 1,2,4]
//
//   --set-invisible / --memory-target: the harness applies the shell's hidden-window residency (controller
//     SetIsVisible(false), MemoryUsageTargetLevel) after load, so a run can be compared with and without it.
//   --renderer-limits: repeats every scenario once per N with WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=
//     --renderer-process-limit=N (audit WV2-03). The env var is also inherited as-is when the flag is absent.
//   Every stage reports `byType` (browser, gpu, renderer, utility, crashpad): the per-process-type split.
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const args = process.argv.slice(2);
const option = (name, fallback) => {
  const index = args.indexOf(`--${name}`);
  return index >= 0 ? args[index + 1] : fallback;
};
const reps = Number(option('reps', '3'));
const exe = option('exe', join(root, 'src-tauri', 'target', 'debug', 'examples', 'window_memory_harness.exe'));
const outFile = option('out', null);
const only = option('only', null)?.split(',');
const setInvisible = args.includes('--set-invisible');
const memoryTarget = option('memory-target', null);
if (memoryTarget && !['low', 'normal'].includes(memoryTarget)) throw new Error('--memory-target is low or normal');
const rendererLimits = option('renderer-limits', null)?.split(',').map((value) => Number(value));
if (rendererLimits?.some((limit) => !Number.isInteger(limit) || limit < 1)) throw new Error('--renderer-limits needs positive integers');
const residencyArgs = [...(setInvisible ? ['--set-invisible'] : []), ...(memoryTarget ? ['--memory-target', memoryTarget] : [])];
const RUN_TIMEOUT_MS = 200_000;

if (process.platform !== 'win32') throw new Error('the harness measures WebView2 and runs on Windows only');
if (!existsSync(exe)) throw new Error(`harness not built: ${exe}`);
if (!existsSync(join(root, 'dist', 'index.html'))) throw new Error('dist/ missing: run `npm run build` first');

const SCENARIOS = [
  { name: 'host-only', args: ['--windows', '0'] },
  ...[1, 2, 6, 12, 17].map((n) => ({ name: `eager-${n}`, args: ['--windows', String(n)] })),
  // Per-surface weight: the lightest and heaviest bundles alone.
  { name: 'single-audio-panel', args: ['--labels', 'audio-panel'] },
  { name: 'single-terminal-panel', args: ['--labels', 'terminal-panel'] },
  { name: 'single-stack-popup', args: ['--labels', 'stack-popup'] },
  // Does destroying 15 of 17 windows return memory (idle teardown / lazy close)?
  { name: 'eager-17-destroy-to-2', args: ['--windows', '17', '--destroy-to', '2'] },
  // Today's shell: 17 hidden windows vs the proposed shape: 2 bars + 5 eager panels.
  { name: 'proposed-eager-6', args: ['--labels', 'top-bar,bottom-bar,search-panel,context-menu-overlay,speech-indicator,audio-panel'] }
].filter((scenario) => !only || only.includes(scenario.name));

function jasonShellCount() {
  const out = spawnSync('tasklist', ['/FI', 'IMAGENAME eq jason-shell.exe', '/FO', 'CSV', '/NH'], { encoding: 'utf8' });
  return (out.stdout ?? '').split('\n').filter((line) => line.toLowerCase().includes('jason-shell.exe')).length;
}

function leftoversFor(profile) {
  const script = `@(Get-CimInstance Win32_Process | Where-Object { $_.ProcessId -ne $PID -and $_.CommandLine -and $_.CommandLine.Contains('${profile.replace(/'/g, "''")}') }).Count`;
  const out = spawnSync('powershell', ['-NoProfile', '-Command', script], { encoding: 'utf8' });
  return Number((out.stdout ?? '').trim()) || 0;
}

function runOnce(scenario, rendererLimit) {
  return new Promise((resolve) => {
    const profile = mkdtempSync(join(tmpdir(), 'jasonshell-window-memory-'));
    const env = rendererLimit ? { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--renderer-process-limit=${rendererLimit}` } : process.env;
    const child = spawn(exe, ['--profile', profile, '--scenario', scenario.name, ...scenario.args, ...residencyArgs], { stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true, env });
    let stdout = '';
    let stderr = '';
    child.stdout.on('data', (chunk) => (stdout += chunk));
    child.stderr.on('data', (chunk) => (stderr += chunk));
    const timer = setTimeout(() => child.kill(), RUN_TIMEOUT_MS);
    child.on('exit', async (code) => {
      clearTimeout(timer);
      await new Promise((r) => setTimeout(r, 1500));
      const leftovers = leftoversFor(profile);
      for (let attempt = 0; attempt < 20; attempt += 1) {
        try { rmSync(profile, { recursive: true, force: true }); break; } catch { await new Promise((r) => setTimeout(r, 500)); }
      }
      const line = stdout.split('\n').find((l) => l.startsWith('{"allLoaded"') || l.includes('"stages"'));
      let result = null;
      try { result = line ? JSON.parse(line) : null; } catch { result = null; }
      resolve({ code, result, leftovers, stderr: stderr.slice(0, 400) });
    });
  });
}

const before = jasonShellCount();
const runs = [];
for (const scenario of SCENARIOS) {
  for (const rendererLimit of rendererLimits ?? [null]) {
    for (let rep = 1; rep <= reps; rep += 1) {
      const run = await runOnce(scenario, rendererLimit);
      runs.push({ scenario: scenario.name, rep, rendererLimit, setInvisible, memoryTarget, ...run });
      const last = run.result?.stages?.at(-1);
      const split = Object.entries(last?.byType ?? {}).map(([type, value]) => `${type}=${value.count}/${(value.privateBytes / 1048576).toFixed(0)}`).join(' ');
      console.error(`${scenario.name}${rendererLimit ? ` limit=${rendererLimit}` : ''} #${rep}: exit=${run.code} loaded=${run.result?.allLoaded} stage=${last?.stage} private=${last ? (last.privateBytes / 1048576).toFixed(0) : '-'} MiB procs=${last?.processes ?? '-'} [${split}] leftovers=${run.leftovers}`);
    }
  }
}
const after = jasonShellCount();
const summary = { jasonShellProcessesBefore: before, jasonShellProcessesAfter: after, machine: { node: process.version }, runs };
if (outFile) writeFileSync(outFile, JSON.stringify(summary, null, 2));
console.log(JSON.stringify(summary));
