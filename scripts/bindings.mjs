// `npm run bindings:generate` writes src/ipc/bindings.ts; `npm run bindings:check` regenerates to a
// temp file and diffs it against the committed file (EOL-insensitive). Release builds never write it.
//
// The generator is the `export_bindings` test in src-tauri/src/ipc/bindings.rs (tauri-specta +
// specta-typescript); it is a no-op unless JASONSHELL_BINDINGS_OUT names the output file.
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const committed = path.join(root, 'src', 'ipc', 'bindings.ts');
const mode = process.argv[2];
if (mode !== 'generate' && mode !== 'check') {
  console.error('usage: node scripts/bindings.mjs <generate|check>');
  process.exit(2);
}

const prepare = spawnSync(process.execPath, [path.join(root, 'scripts', 'prepare-rustc-wrapper.mjs')], { cwd: root, stdio: 'inherit' });
if (prepare.status !== 0) process.exit(prepare.status ?? 1);

const tempDir = mode === 'check' ? mkdtempSync(path.join(tmpdir(), 'jasonshell-bindings-')) : null;
const out = tempDir ? path.join(tempDir, 'bindings.ts') : committed;
const run = spawnSync('cargo', ['test', '--manifest-path', path.join(root, 'src-tauri', 'Cargo.toml'), '--bin', 'jason-shell', 'export_bindings', '--', '--exact', 'ipc::bindings::tests::export_bindings'], {
  cwd: root,
  stdio: 'inherit',
  env: { ...process.env, JASONSHELL_BINDINGS_OUT: out, CARGO_INCREMENTAL: process.env.CARGO_INCREMENTAL ?? '0' }
});
if (run.status !== 0) {
  if (tempDir) rmSync(tempDir, { recursive: true, force: true });
  process.exit(run.status ?? 1);
}
if (mode === 'generate') {
  console.log('wrote src/ipc/bindings.ts');
  process.exit(0);
}
const normalize = (text) => text.replace(/\r\n/g, '\n');
const fresh = normalize(readFileSync(out, 'utf8'));
rmSync(tempDir, { recursive: true, force: true });
const current = normalize(readFileSync(committed, 'utf8'));
if (fresh === current) {
  console.log('bindings:check ok (src/ipc/bindings.ts is current)');
  process.exit(0);
}
const a = current.split('\n');
const b = fresh.split('\n');
let line = 0;
while (line < a.length && line < b.length && a[line] === b[line]) line += 1;
console.error(`src/ipc/bindings.ts is stale (first difference at line ${line + 1}).\n  committed: ${a[line] ?? '<eof>'}\n  generated: ${b[line] ?? '<eof>'}\nRun \`npm run bindings:generate\`.`);
writeFileSync(path.join(tmpdir(), 'jasonshell-bindings.generated.ts'), fresh);
process.exit(1);
