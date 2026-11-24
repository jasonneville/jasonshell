// Runs the #[ignore]d `perf_baseline` timing tests with optimizations.
//
// Safety: the build goes to src-tauri/target/perf (CARGO_TARGET_DIR) using the
// custom `perf` profile, so src-tauri/target/release/jason-shell.exe -- the binary
// a running shell may be executing -- is never rebuilt or overwritten.
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { resolve } from 'node:path';

const root = fileURLToPath(new URL('../', import.meta.url));
const targetDir = resolve(root, 'src-tauri', 'target', 'perf');

const prepare = spawnSync(process.execPath, [resolve(root, 'scripts', 'prepare-rustc-wrapper.mjs')], {
  cwd: root,
  stdio: 'inherit',
});
if (prepare.status !== 0) process.exit(prepare.status ?? 1);

const args = [
  'test',
  '--manifest-path', resolve(root, 'src-tauri', 'Cargo.toml'),
  '--profile', 'perf',
  '--bin', 'jason-shell',
  'perf_baseline',
  '--',
  '--ignored',
  '--nocapture',
  '--test-threads=1',
];
const result = spawnSync('cargo', args, {
  cwd: root,
  stdio: 'inherit',
  env: { ...process.env, CARGO_TARGET_DIR: targetDir },
});
process.exit(result.status ?? 1);
