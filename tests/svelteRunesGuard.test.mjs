import assert from 'node:assert/strict';
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { compile } from 'svelte/compiler';

// Structured guard: every component must compile in runes mode with no implicit-reactivity hazards.
// Compiler errors cover `$:`, `export let`, `<slot>` bridges and legacy imports; the
// `non_reactive_update` warning catches a plain `let` that is reassigned and rendered (it would
// silently stop updating once `compilerOptions.runes` is on).
//
// PENDING may only shrink: delete an entry as soon as its component migrates. A listed file that
// already passes fails this test so the list cannot go stale.
const PENDING = new Set([]);
const BLOCKING_WARNINGS = new Set(['non_reactive_update']);

const root = fileURLToPath(new URL('../', import.meta.url));

function svelteFiles(directory, out = []) {
  for (const name of readdirSync(join(root, directory))) {
    const path = `${directory}/${name}`;
    if (statSync(join(root, path)).isDirectory()) svelteFiles(path, out);
    else if (name.endsWith('.svelte')) out.push(path);
  }
  return out;
}

function runesProblems(path) {
  try {
    const { warnings } = compile(readFileSync(join(root, path), 'utf8'), {
      filename: join(root, path),
      generate: 'client',
      runes: true
    });
    return warnings.filter((warning) => BLOCKING_WARNINGS.has(warning.code)).map((warning) => `${warning.code}: ${warning.message}`);
  } catch (error) {
    return [`${error.code ?? 'error'}: ${String(error.message).split('\n')[0]}`];
  }
}

const files = svelteFiles('src');

test('the pending list only names components that exist', () => {
  const known = new Set(files);
  assert.deepEqual([...PENDING].filter((path) => !known.has(path)), []);
});

for (const path of files) {
  const pending = PENDING.has(path);
  test(`${path} ${pending ? 'is still pending runes migration' : 'compiles in runes mode'}`, () => {
    const problems = runesProblems(relative('.', path));
    if (pending) {
      assert.notEqual(problems.length, 0, `${path} already passes runes mode: remove it from PENDING`);
    } else {
      assert.deepEqual(problems, []);
    }
  });
}
