import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { checkDocs, oversizedSpecEntries, relativeLinks, REQUIRED_FILES, ROOT } from '../scripts/docs-check.mjs';
import { LEDGER_PATH, listedFiles } from '../scripts/generate-text-test-ledger.mjs';
import { countTests, listTestFiles } from './support/textAssertionAnalysis.mjs';
import { readFileSync } from 'node:fs';

test('docs:check passes on the repository (required files exist, active doc links resolve)', () => {
  assert.deepEqual(checkDocs(), []);
});

test('docs:check reports missing required files and broken relative links', () => {
  const root = mkdtempSync(join(tmpdir(), 'docs-check-'));
  try {
    mkdirSync(join(root, 'docs'), { recursive: true });
    writeFileSync(join(root, 'README.md'), '[ok](docs/a.md) [gone](docs/missing.md) [web](https://example.com) [anchor](#x)\n```\n[code](nope.md)\n```\n');
    writeFileSync(join(root, 'docs', 'a.md'), 'a');
    const problems = checkDocs(root);
    assert.ok(problems.some((p) => p === 'README.md: broken link docs/missing.md'));
    assert.ok(!problems.some((p) => p.includes('docs/a.md') || p.includes('nope.md')));
    for (const file of REQUIRED_FILES.filter((f) => f !== 'README.md')) assert.ok(problems.includes(`required file missing: ${file}`));
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('relativeLinks ignores absolute urls, anchors and fenced code', () => {
  assert.deepEqual(relativeLinks('[a](x/y.md#frag) [b](http://h) [c](#top) [d](mailto:a@b)'), ['x/y.md']);
});

test('text-test ledger lists every test file (run npm run docs:ledger after adding one)', () => {
  const listed = new Set(listedFiles(readFileSync(LEDGER_PATH, 'utf8')));
  const missing = listTestFiles().filter((file) => !listed.has(file));
  assert.deepEqual(missing, [], 'add new test files to the ledger: npm run docs:ledger');
});

test('invariant tests listed in the ledger must exist and contain tests (deleting one needs a ledger edit)', () => {
  const ledger = readFileSync(LEDGER_PATH, 'utf8');
  const rows = [...ledger.matchAll(/^\| ([\w.-]+\.test\.mjs) \| invariant \|/gm)].map((m) => m[1]);
  assert.ok(rows.length > 0, 'ledger lists invariant tests');
  const present = new Set(listTestFiles());
  const missing = rows.filter((file) => !present.has(file));
  assert.deepEqual(missing, [], 'invariant test file removed without updating the ledger (run npm run docs:ledger and justify in the removal table)');
  for (const file of rows) {
    const source = readFileSync(new URL(`./${file}`, import.meta.url), 'utf8');
    assert.ok(countTests(source) > 0, `${file} must contain at least one test`);
  }
});

test('oversizedSpecEntries flags long bullets and paragraphs but skips table rows and fenced code', () => {
  const long = 'x'.repeat(30);
  const text = ['# H', `- ${long}`, `| ${long} |`, '```', long, '```', 'short', long].join('\n');
  assert.deepEqual(oversizedSpecEntries(text, 20).map((e) => e.line), [2, 8]);
  assert.deepEqual(oversizedSpecEntries('- ok\n| a | b |\n', 20), []);
});

test('master_spec.md keeps every entry within the length cap', () => {
  const oversized = oversizedSpecEntries(readFileSync(join(ROOT, 'master_spec.md'), 'utf8'));
  assert.deepEqual(oversized.map((e) => `line ${e.line} (${e.length})`), []);
});
