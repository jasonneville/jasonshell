import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { REPO_ROOT, analyseAll } from './textAssertionAnalysis.mjs';

export const BASELINE_PATH = join(REPO_ROOT, 'tests', 'fixtures', 'textAssertionBaseline.json');

export function loadBaseline(path = BASELINE_PATH) {
  if (!existsSync(path)) throw new Error(`Missing ratchet baseline ${path}; create it with: npm run test:text-ratchet -- --init`);
  return JSON.parse(readFileSync(path, 'utf8'));
}

/** Pure comparison. Returns { violations: string[], improvements: string[] }. */
export function compareToBaseline(current, baseline) {
  const violations = [];
  const improvements = [];
  const base = baseline.files ?? {};
  for (const [file, { count }] of Object.entries(current.files)) {
    const allowed = base[file];
    if (allowed === undefined) {
      if (count > 0) violations.push(`new file ${file} has ${count} source-text assertions (baseline allows 0). Write a behaviour/structured test instead.`);
    } else if (count > allowed) {
      violations.push(`${file}: ${count} source-text assertions > baseline ${allowed}.`);
    } else if (count < allowed) {
      improvements.push(`${file}: ${count} < baseline ${allowed}`);
    }
  }
  for (const file of Object.keys(base)) if (!(file in current.files)) improvements.push(`${file}: removed`);
  if (current.total > baseline.total) violations.push(`total ${current.total} > baseline ${baseline.total}.`);
  else if (current.total < baseline.total) improvements.push(`total ${current.total} < baseline ${baseline.total}`);
  return { violations, improvements };
}

export function buildBaseline(current) {
  const files = {};
  for (const [file, { count }] of Object.entries(current.files)) if (count > 0) files[file] = count;
  return { description: 'Per-file count of source-text assertions (see tests/support/textAssertionAnalysis.mjs). Ratchet: may only go down. Update with npm run test:text-ratchet -- --update', total: current.total, files };
}

export function runRatchetCli(argv = process.argv.slice(2), log = console.log) {
  const current = analyseAll();
  if (argv.includes('--init')) {
    if (existsSync(BASELINE_PATH) && !argv.includes('--force')) {
      log('refusing --init: a baseline already exists (it may only go down). Use --update, or --init --force to recreate it deliberately.');
      return 1;
    }
    writeFileSync(BASELINE_PATH, `${JSON.stringify(buildBaseline(current), null, 2)}\n`);
    log(`baseline written: total ${current.total}`);
    return 0;
  }
  const baseline = loadBaseline();
  const { violations, improvements } = compareToBaseline(current, baseline);
  if (violations.length) {
    for (const v of violations) log(`RATCHET VIOLATION: ${v}`);
    return 1;
  }
  if (argv.includes('--update')) {
    writeFileSync(BASELINE_PATH, `${JSON.stringify(buildBaseline(current), null, 2)}\n`);
    log(`baseline lowered to total ${current.total} (${improvements.length} improvement(s))`);
    return 0;
  }
  log(`text-assertion ratchet ok: total ${current.total} (baseline ${baseline.total})`);
  if (improvements.length) log(`${improvements.length} file(s) improved; run: npm run test:text-ratchet -- --update`);
  return 0;
}
