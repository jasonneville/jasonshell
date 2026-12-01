// Drives the speech model load probe (src-tauri/examples/speech_model_load_probe.rs). Each run is a fresh
// standalone process (ORT init included). Read-only on the model dir; never starts jason-shell.exe.
//
//   cargo build --release --manifest-path src-tauri/Cargo.toml --example speech_model_load_probe
//   node scripts/perf-speech-model-load.mjs [--runs 5] [--variants default,threads,optcache] [--model <dir>] [--exe <path>] [--out <json>]
//
// Note: the OS file cache is warm after the first run, so run #1 approximates a colder load, not a true
// post-boot cold load.
import { spawnSync } from 'node:child_process';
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
const runs = Number(option('runs', '5'));
const variants = option('variants', 'default,threads,optcache').split(',');
const model = option('model', null);
const exe = option('exe', join(root, 'src-tauri', 'target', 'release', 'examples', 'speech_model_load_probe.exe'));
const outFile = option('out', null);
const RUN_TIMEOUT_MS = 300_000;

if (process.platform !== 'win32') throw new Error('the probe measures Windows process memory');
if (!existsSync(exe)) throw new Error(`probe not built: ${exe}`);

const median = (values) => {
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
};
const stat = (values) =>
  values.length ? `${median(values).toFixed(0)} (${Math.min(...values).toFixed(0)}-${Math.max(...values).toFixed(0)})` : 'n/a';

const results = [];
for (const variant of variants) {
  const cacheDir = mkdtempSync(join(tmpdir(), 'jasonshell-speech-optcache-'));
  const rows = [];
  for (let run = 1; run <= runs; run += 1) {
    const probeArgs = ['--variant', variant, '--cache-dir', cacheDir, ...(model ? ['--model', model] : [])];
    const out = spawnSync(exe, probeArgs, { encoding: 'utf8', timeout: RUN_TIMEOUT_MS, windowsHide: true });
    const line = (out.stdout ?? '').trim().split('\n').pop();
    try {
      const parsed = JSON.parse(line);
      if (parsed.error) throw new Error(parsed.error);
      rows.push(parsed);
      console.error(`${variant} run ${run}/${runs}: load ${parsed.load_ms} ms`);
    } catch (error) {
      console.error(`${variant} run ${run}/${runs} FAILED: ${error.message} ${(out.stderr ?? '').slice(0, 300)}`);
    }
  }
  rmSync(cacheDir, { recursive: true, force: true });
  results.push({ variant, rows });
}

const pick = (rows, fn) => rows.map(fn).filter((value) => Number.isFinite(value));
const table = results.map(({ variant, rows }) => ({
  variant,
  ok: `${rows.length}/${runs}`,
  'load ms': stat(pick(rows, (r) => r.load_ms)),
  'first-call 1s ms': stat(pick(rows, (r) => r.first_transcribe_1s_ms)),
  '2nd-call 5s ms': stat(pick(rows, (r) => r.second_call_5s_ms)),
  'warm 1s ms': stat(pick(rows, (r) => r.warm_transcribe_1s_ms)),
  'warm 5s ms': stat(pick(rows, (r) => r.warm_transcribe_5s_ms)),
  'loaded priv MB': stat(pick(rows, (r) => r.memory.after_load.private_mb)),
  'after-warm priv MB': stat(pick(rows, (r) => r.memory.after_warm.private_mb)),
  'peak commit MB': stat(pick(rows, (r) => r.memory.after_warm.peak_pagefile_mb)),
  'drop+1s priv MB': stat(pick(rows, (r) => r.memory.after_drop_1s.private_mb)),
  'drop+5s priv MB': stat(pick(rows, (r) => r.memory.after_drop_5s.private_mb)),
  'baseline priv MB': stat(pick(rows, (r) => r.memory.baseline.private_mb)),
  'after-drop WS MB': stat(pick(rows, (r) => r.memory.after_drop_5s.working_set_mb))
}));
console.log('Only first-call 1s is a true first call; the 5s call runs second. after-drop minus baseline is the residual the ORT env/allocator keeps, not what can be reclaimed. cells: median (min-max). OS file cache is warm after the first run: run #1 approximates a colder load, not a true post-boot cold load.');
console.table(table);
const cacheRow = results.find((r) => r.variant === 'optcache')?.rows[0];
if (cacheRow?.cache_files) console.log('optcache files written:', JSON.stringify(cacheRow.cache_files));
if (outFile) writeFileSync(outFile, JSON.stringify(results, null, 2));
