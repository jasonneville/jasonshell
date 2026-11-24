// `npm run test:browser`: runs every tests/browser/specs/*.spec.mjs with the Node test runner on top of
// playwright-core and the system Edge/Chrome (headless). Traces/screenshots of failures go to the git-ignored
// test-results/browser/. Pass spec names/paths to run a subset: npm run test:browser -- forced-colors
import { readdirSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const specsDir = join(root, 'tests', 'browser', 'specs');

export function selectSpecs(all, filters) {
  if (!filters.length) return all;
  return all.filter((file) => filters.some((filter) => file.includes(filter)));
}

export function runBrowserTests(argv = process.argv.slice(2)) {
  const all = readdirSync(specsDir).filter((file) => file.endsWith('.spec.mjs')).sort();
  const specs = selectSpecs(all, argv.filter((arg) => !arg.startsWith('-')));
  if (!specs.length) {
    console.error(`No browser spec matches ${argv.join(' ')}. Available: ${all.join(', ')}`);
    return 1;
  }
  const result = spawnSync(process.execPath, ['--test', '--test-concurrency=2', '--test-timeout=180000', ...specs.map((file) => join(specsDir, file))], { cwd: root, stdio: 'inherit' });
  if (result.error) throw result.error;
  return result.status ?? 1;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) process.exitCode = runBrowserTests();
