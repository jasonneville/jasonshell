import assert from 'node:assert/strict';
import test from 'node:test';
import { analyseSource, analyseAll } from './support/textAssertionAnalysis.mjs';
import { buildBaseline, compareToBaseline, loadBaseline } from './support/textRatchet.mjs';

// Freeze policy (docs/testing/README.md): the count of source-text assertions may only go down.
test('source-text assertions never exceed the committed baseline (per file and total)', () => {
  const { violations } = compareToBaseline(analyseAll(), loadBaseline());
  assert.deepEqual(violations, [], `Do not add regex-over-source tests; use behaviour or structured tests.\n${violations.join('\n')}`);
});

test('comparison flags rising counts, new files and total, and allows reductions', () => {
  const baseline = { total: 5, files: { 'a.test.mjs': 3, 'b.test.mjs': 2 } };
  const ok = compareToBaseline({ total: 4, files: { 'a.test.mjs': { count: 2 }, 'b.test.mjs': { count: 2 }, 'c.test.mjs': { count: 0 } } }, baseline);
  assert.deepEqual(ok.violations, []);
  assert.equal(ok.improvements.length, 2);
  const bad = compareToBaseline({ total: 7, files: { 'a.test.mjs': { count: 4 }, 'b.test.mjs': { count: 2 }, 'c.test.mjs': { count: 1 } } }, baseline);
  assert.equal(bad.violations.length, 3);
  assert.deepEqual(buildBaseline({ total: 3, files: { 'a.test.mjs': { count: 3 }, 'z.test.mjs': { count: 0 } } }).files, { 'a.test.mjs': 3 });
});

const analyse = (code) => analyseSource('fixture.test.mjs', code);

test('analyser counts assertions over read source, including helpers, aliases and derived values', () => {
  const direct = analyse(`import assert from 'node:assert/strict'; import { readFileSync } from 'node:fs';
    const src = readFileSync(new URL('../src/a.ts', import.meta.url), 'utf8');
    assert.match(src, /a/); assert.doesNotMatch(src, /b/); assert.ok(src.includes('c')); assert.ok(/d/.test(src));`);
  assert.equal(direct.count, 4);
  const helpers = analyse(`import assert from 'node:assert/strict'; import { readRepoFile as source, normalizeRust } from './support/repoSource.mjs';
    const rs = normalizeRust(source('src-tauri/src/x.rs'));
    function extract(text, name) { return text.slice(text.indexOf(name)); }
    const body = extract(rs, 'fn x'); const [first] = [body];
    assert.match(body, /x/); assert.match(first, /y/);
    function expectIn(text, re) { assert.match(text, re); }
    expectIn(rs, /z/);`);
  assert.equal(helpers.count, 3);
});

test('analyser ignores structured and behavioural assertions', () => {
  const result = analyse(`import assert from 'node:assert/strict'; import { readFileSync, mkdtempSync } from 'node:fs'; import { tmpdir } from 'node:os';
    const json = JSON.parse(readFileSync(new URL('../x.json', import.meta.url), 'utf8'));
    assert.ok(json.items.includes('a')); assert.equal(json.n, 1);
    const dir = mkdtempSync(tmpdir() + '/x'); const out = readFileSync(dir + '/o.txt', 'utf8');
    assert.match(out, /produced/);
    assert.match(String(compute()), /ok/);`);
  assert.equal(result.count, 0);
});
