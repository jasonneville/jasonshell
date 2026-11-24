// Cargo examples embed their frontend with tauri::generate_context!, which fails (proc macro panic) when the
// frontendDist directory is missing. They are git-ignored build outputs, so a clean checkout (CI) must create
// minimal placeholders before `cargo test/check/clippy` compile `--all-targets`. Real builds are never overwritten.
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
export const EXAMPLE_DISTS = ['dist-text-probe', 'dist-p03-experiment'];
const PLACEHOLDER = '<!doctype html><meta charset="utf-8"><title>example placeholder</title><p>Placeholder frontend so cargo examples compile; build the real one with the matching npm script.</p>\n';

export function prepareExampleDists(base = root) {
  const created = [];
  for (const name of EXAMPLE_DISTS) {
    const dir = join(base, name);
    const index = join(dir, 'index.html');
    if (existsSync(index)) continue;
    mkdirSync(dir, { recursive: true });
    writeFileSync(index, PLACEHOLDER);
    created.push(name);
  }
  return created;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const created = prepareExampleDists();
  if (created.length) console.log(`created placeholder example dists: ${created.join(', ')}`);
}
