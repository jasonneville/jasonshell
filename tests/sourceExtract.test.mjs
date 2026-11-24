import assert from 'node:assert/strict';
import test from 'node:test';
import { extractBlockAfter, extractFunction, matchBrace, readSource } from './support/sourceExtract.mjs';

test('extractFunction handles Rust braces inside strings, raw strings, chars, lifetimes and comments', () => {
  const src = [
    'pub(crate) async fn first<T>(x: &\'a str) -> Result<(), String> where T: Copy {',
    '    let s = "}"; let r = r#"} { "#; let c = \'}\'; // }',
    '    /* } */ let lifetime: &\'static str = "ok";',
    '    if true { 1 } else { 2 };',
    '}',
    'fn second() { let marker = 2; }',
  ].join('\n');
  const first = extractFunction(src, 'first');
  assert.ok(first.startsWith('pub(crate) async fn first'));
  assert.ok(first.endsWith('}'));
  assert.ok(first.includes('"ok"') && !first.includes('second'));
  assert.equal(extractFunction(src, 'second', { inner: true }).trim(), 'let marker = 2;');
});

test('extractFunction handles TS/JS template literals, regex literals and nested braces', () => {
  const src = [
    'export async function load(a) {',
    '  const t = `${a} } ${ {b: 1}.b }`;',
    '  const re = /[}]\\}/.test(t);',
    "  const q = '}';",
    '  return { re, q };',
    '}',
    'function load2() { return 1; }',
  ].join('\n');
  const body = extractFunction(src, 'load');
  assert.ok(body.startsWith('export async function load'));
  assert.ok(body.includes('return { re, q };') && !body.includes('load2'));
});

test('extractFunction supports occurrences and fails loudly when missing (no vacuous empty text)', () => {
  const src = 'function dup() { return 1; }\nfunction dup() { return 2; }';
  assert.ok(extractFunction(src, 'dup', { occurrence: 1 }).includes('return 2'));
  assert.throws(() => extractFunction(src, 'dup', { occurrence: 2 }), /occurrence 2 should exist/);
  assert.throws(() => extractFunction(src, 'absent'), /should exist/);
  assert.throws(() => extractFunction('fn broken() { {', 'broken'), /should close/);
});

test('extractBlockAfter and matchBrace return balanced inner text', () => {
  const src = 'spawn_blocking(move || { let a = "}"; { nested } });';
  assert.equal(extractBlockAfter(src, /spawn_blocking\(move \|\|/, { rust: true }).trim(), 'let a = "}"; { nested }');
  assert.equal(matchBrace('{ "}" }', 0, true), 6);
});

test('readSource resolves relative to tests/ and throws on a missing file', () => {
  assert.equal(JSON.parse(readSource('../package.json')).name, 'jasonShell');
  assert.throws(() => readSource('../src/definitely-missing-file.ts'), /missing or unreadable/);
});

test('stripCfgTestModules removes only cfg(test) modules and keeps comments and later items', async () => {
  const { stripCfgTestModules } = await import('./support/sourceExtract.mjs');
  const src = ['fn keep() {} // stash@{N}', '#[cfg(test)]', 'fn helper() {}', '#[cfg(test)]', 'mod tests {', '    fn gone() { let s = "}"; }', '}', 'fn after() {}'].join('\n');
  const out = stripCfgTestModules(src);
  assert.ok(out.includes('stash@{N}') && out.includes('fn helper') && out.includes('fn after'));
  assert.ok(!out.includes('gone') && !out.includes('mod tests'));
});
