import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readdirSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import postcss from 'postcss';
import { readRepoFile } from './support/repoSource.mjs';
import { inlineStyles, markupNodes } from './support/svelteControls.mjs';

// Ratchet: counts may only go down. Lower the baseline when you remove a literal;
// never raise it. Every file that is not listed allows none.
const BASELINE = 'tests/fixtures/design-system-baseline.json';
const baseline = JSON.parse(readRepoFile(BASELINE));
const root = fileURLToPath(new URL('../', import.meta.url));
const TOKENS = 'src/ui/tokens.css';

function walk(directory, out = []) {
  for (const name of readdirSync(join(root, directory))) {
    const path = `${directory}/${name}`;
    if (statSync(join(root, path)).isDirectory()) walk(path, out);
    else if (/\.(css|svelte)$/.test(name)) out.push(relative(root, join(root, path)).replaceAll('\\', '/'));
  }
  return out;
}

const files = walk('src').filter((path) => path !== TOKENS && !path.startsWith('src/assets/'));
const stylesheets = new Map([TOKENS, ...files].map((path) => {
  const source = readRepoFile(path);
  const css = path.endsWith('.svelte') ? [...source.matchAll(/<style[^>]*>([\s\S]*?)<\/style>/g)].map((match) => match[1]).join('\n') : source;
  return [path, postcss.parse(css, { from: path })];
}));

const LENGTH = /(?:^|[^\w-])\d*\.?\d+(?:px|rem|em|pt|vw|vh|ch)\b/;
const TIME = /(?:^|[^\w-])(?!0m?s\b)\d*\.?\d+m?s\b/;

function literals(path) {
  const found = { fontSize: [], radius: [], duration: [], inlineStyle: [] };
  scan(stylesheets.get(path), found);
  if (path.endsWith('.svelte')) {
    for (const style of inlineStyles(path)) {
      const inline = { fontSize: [], radius: [], duration: [] };
      scan(postcss.parse(`a{${style}}`), inline);
      found.inlineStyle.push(...Object.values(inline).flat());
    }
  }
  return found;
}

function scan(tree, found) {
  tree.walkDecls(({ prop, value, source }) => {
    const entry = `${source.start.line}: ${prop}: ${value}`;
    if (prop === 'font-size' && LENGTH.test(value)) found.fontSize.push(entry);
    if (prop === 'font' && LENGTH.test(value)) found.fontSize.push(entry);
    if (/^border(?:-\w+-\w+)?-radius$/.test(prop) && LENGTH.test(value)) found.radius.push(entry);
    if (/^(?:transition|animation)(?:-duration|-delay)?$/.test(prop) && TIME.test(value)) found.duration.push(entry);
  });
}

for (const kind of baseline.kinds) {
  test(`no new ${kind} literals outside ${TOKENS}`, () => {
    const over = [];
    for (const path of files) {
      const found = literals(path)[kind];
      const allowed = baseline.literals[path]?.[kind] ?? 0;
      if (found.length > allowed) over.push(`${path}: ${found.length} > ${allowed}\n  ${found.join('\n  ')}`);
    }
    assert.deepEqual(over, [], 'use a --js-* token from src/ui/tokens.css');
  });
}

test('migrated surfaces add no raw <button>; they use the src/ui primitives', () => {
  const over = [];
  for (const [path, allowed] of Object.entries(baseline.rawButtons)) {
    const count = markupNodes(path).filter(({ name }) => name === 'button').length;
    if (count > allowed) over.push(`${path}: ${count} > ${allowed}`);
  }
  assert.deepEqual(over, []);
});

test('the baseline lists only files that exist and still need their allowance', () => {
  for (const [path, kinds] of Object.entries(baseline.literals)) {
    assert.ok(stylesheets.has(path), `${path} no longer exists`);
    const found = literals(path);
    for (const [kind, allowed] of Object.entries(kinds)) assert.equal(found[kind].length, allowed, `${path} ${kind}: lower the baseline`);
  }
  for (const [path, allowed] of Object.entries(baseline.rawButtons)) {
    assert.equal(markupNodes(path).filter(({ name }) => name === 'button').length, allowed, `${path}: lower the baseline`);
  }
});

/** Why the proposed baseline is looser than the one it replaces; empty when it is not. */
function loosened(before, after) {
  const problems = [];
  const kinds = before.kinds ?? ['fontSize', 'radius', 'duration'];
  const total = (source, kind) => Object.values(source.literals).reduce((sum, counts) => sum + (counts[kind] ?? 0), 0);
  for (const kind of kinds) {
    if (!after.kinds.includes(kind)) problems.push(`${kind} is no longer checked`);
    // Totals, so splitting a file can carry its literals along without adding any.
    if (total(after, kind) > total(before, kind)) problems.push(`${kind}: ${total(after, kind)} > ${total(before, kind)}`);
  }
  for (const [path, allowed] of Object.entries(before.rawButtons)) {
    if (!stylesheets.has(path)) continue;
    if (!(path in after.rawButtons)) problems.push(`${path} is no longer checked for raw buttons`);
    else if (after.rawButtons[path] > allowed) problems.push(`${path} raw buttons: ${after.rawButtons[path]} > ${allowed}`);
  }
  for (const prefix of after.inlineProperties) if (!before.inlineProperties.includes(prefix)) problems.push(`new inline property exemption ${prefix}`);
  return problems;
}

test('raising the baseline is refused: it may not be looser than the base commit', (t) => {
  // CI checks out a commit (or a PR merge, whose first parent is the base), so HEAD^1 is
  // the base there; locally HEAD is, which covers uncommitted raises.
  const bases = [
    process.env.DESIGN_SYSTEM_BASE,
    process.env.GITHUB_BASE_REF && `origin/${process.env.GITHUB_BASE_REF}`,
    process.env.CI ? 'HEAD^1' : 'HEAD'
  ].filter(Boolean);
  for (const base of bases) {
    const commit = spawnSync('git', ['rev-parse', '--verify', '--quiet', `${base}^{commit}`], { cwd: root, encoding: 'utf8' });
    if (commit.status !== 0) continue;
    const shown = spawnSync('git', ['show', `${commit.stdout.trim()}:${BASELINE}`], { cwd: root, encoding: 'utf8' });
    if (shown.status !== 0) { t.skip(`${base} predates the baseline`); return; }
    assert.deepEqual(loosened(JSON.parse(shown.stdout), baseline), [], `compared with ${base}`);
    return;
  }
  t.skip('no base commit available (no git, or a shallow checkout: CI needs fetch-depth 2)');
});

test('the raise check catches raised totals, dropped checks and new exemptions, and allows moves and cuts', () => {
  const before = { kinds: ['fontSize'], literals: { 'a.css': { fontSize: 2 } }, rawButtons: { 'src/components/TopBar.svelte': 1 }, inlineProperties: [] };
  const change = (patch) => loosened(before, { ...before, ...patch });
  assert.deepEqual(change({}), []);
  assert.deepEqual(change({ literals: { 'a.css': { fontSize: 1 }, 'b.css': { fontSize: 1 } } }), []);
  assert.deepEqual(change({ literals: {} }), []);
  assert.deepEqual(change({ kinds: ['fontSize', 'radius'], literals: { 'a.css': { fontSize: 2, radius: 9 } } }), [], 'a new kind starts at its current count');
  assert.equal(change({ literals: { 'a.css': { fontSize: 3 } } }).length, 1);
  assert.equal(change({ kinds: [] }).length, 1);
  assert.equal(change({ rawButtons: { 'src/components/TopBar.svelte': 2 } }).length, 1);
  assert.equal(change({ rawButtons: {} }).length, 1);
  assert.equal(change({ inlineProperties: ['--js-'] }).length, 1);
});

test('inline styles are scanned, and expressions are not literals', () => {
  const inline = { fontSize: [], radius: [], duration: [] };
  scan(postcss.parse('a{font-size: var(--expression)px; border-radius: 3px; transition: opacity 90ms}'), inline);
  assert.deepEqual(Object.values(inline).map((found) => found.length), [0, 1, 1]);
  assert.ok(inlineStyles('src/components/CommandPanelSurface.svelte').some((style) => style.includes('--command-list-width: var(--expression)px')));
  assert.ok(inlineStyles('src/ui/VirtualList.svelte').includes('height: var(--expression)px'));
});

test('every --js-* custom property that is read without a fallback is defined', () => {
  const defined = new Set();
  for (const tree of stylesheets.values()) tree.walkDecls(/^--js-/, ({ prop }) => { defined.add(prop); });
  const missing = [];
  for (const [path, tree] of stylesheets) {
    tree.walkDecls(({ value, source }) => {
      for (const [, name] of value.matchAll(/var\((--js-[\w-]+)\s*\)/g)) {
        // Custom-theme inputs and component inputs are set inline by script.
        if (!defined.has(name) && !baseline.inlineProperties.some((prefix) => name.startsWith(prefix))) missing.push(`${path}:${source.start.line} ${name}`);
      }
    });
  }
  assert.deepEqual(missing, []);
});

test('tokens keep the 24px target minimum and the 12px text floor in every density', () => {
  stylesheets.get(TOKENS).walkDecls(({ prop, value }) => {
    if (/^--js-(?:control|target)-/.test(prop)) assert.ok(parseFloat(value) >= 24, `${prop}: ${value}`);
    if (/^--js-text-/.test(prop)) assert.ok(parseFloat(value) >= 12, `${prop}: ${value}`);
    // Bottom bar text and file attribute badges are the deliberate exceptions, with their own lower floor.
    if (/^--js-(?:taskbar|badge)-font-size$/.test(prop)) assert.ok(parseFloat(value) >= 11, `${prop}: ${value}`);
  });
});

test('reduced motion collapses every duration token', () => {
  const durations = new Set();
  const collapsed = new Set();
  stylesheets.get(TOKENS).walkDecls(/^--js-duration-/, ({ prop, value, parent }) => {
    if (parent.parent.type === 'atrule' && /prefers-reduced-motion/.test(parent.parent.params)) {
      assert.equal(value, '1ms');
      collapsed.add(prop);
    } else durations.add(prop);
  });
  assert.deepEqual([...collapsed].sort(), [...durations].sort());
});
