// Shared, literal/comment-aware extraction helpers for the remaining source-contract tests.
// One implementation replaces the per-file copies of extractFunction (TST-02/TST-06). The scanner skips
// strings, template literals, char literals, raw strings and comments, so braces inside them do not
// unbalance the match. It throws (never returns '' / null) when something is missing.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const TESTS_DIR = new URL('../', import.meta.url);

/** Reads a path relative to the tests/ directory (for example '../src/App.svelte'); throws when missing. */
export function readSource(relativeFromTests) {
  try {
    return readFileSync(new URL(relativeFromTests, TESTS_DIR), 'utf8');
  } catch (error) {
    throw new Error(`Required source file is missing or unreadable: ${relativeFromTests} (${error.code ?? error.message})`, { cause: error });
  }
}

const IDENT = /[A-Za-z0-9_]/;
const REGEX_PRECEDERS = new Set(['(', ',', '=', ':', '[', '!', '&', '|', '?', '{', '}', ';', '+', '-', '*', '%', '<', '>', '~', '^']);

/** End (exclusive) of a literal/comment starting at i, or -1. `rust` toggles char/raw-string rules. */
function skipLiteral(text, i, rust) {
  const ch = text[i];
  const next = text[i + 1];
  if (ch === '/' && next === '/') {
    const end = text.indexOf('\n', i);
    return end === -1 ? text.length : end;
  }
  if (ch === '/' && next === '*') {
    let depth = 1;
    let j = i + 2;
    while (j < text.length && depth > 0) {
      if (rust && text[j] === '/' && text[j + 1] === '*') { depth += 1; j += 2; }
      else if (text[j] === '*' && text[j + 1] === '/') { depth -= 1; j += 2; }
      else j += 1;
    }
    return j;
  }
  if (ch === '"' || (!rust && ch === "'")) {
    let j = i + 1;
    while (j < text.length && text[j] !== ch) j += text[j] === '\\' ? 2 : 1;
    return j + 1;
  }
  if (!rust && ch === '`') {
    let j = i + 1;
    while (j < text.length && text[j] !== '`') {
      if (text[j] === '\\') j += 2;
      else if (text[j] === '$' && text[j + 1] === '{') j = matchBrace(text, j + 1, false) + 1;
      else j += 1;
    }
    return j + 1;
  }
  if (rust && (ch === 'r' || (ch === 'b' && next === 'r')) && !(i > 0 && IDENT.test(text[i - 1]))) {
    const m = /^b?r(#*)"/.exec(text.slice(i, i + 40));
    if (m) {
      const close = `"${m[1]}`;
      const end = text.indexOf(close, i + m[0].length);
      return end === -1 ? text.length : end + close.length;
    }
  }
  if (rust && ch === "'") {
    const m = /^'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]+\}|.)|[^\\'\n])'/.exec(text.slice(i, i + 14));
    if (m) return i + m[0].length;
  }
  if (!rust && ch === '/') {
    let k = i - 1;
    while (k >= 0 && /\s/.test(text[k])) k -= 1;
    if (k < 0 || REGEX_PRECEDERS.has(text[k]) || /\breturn$/.test(text.slice(Math.max(0, k - 6), k + 1))) {
      let j = i + 1;
      let inClass = false;
      while (j < text.length && text[j] !== '\n') {
        if (text[j] === '\\') j += 2;
        else if (text[j] === '[') { inClass = true; j += 1; }
        else if (text[j] === ']') { inClass = false; j += 1; }
        else if (text[j] === '/' && !inClass) return j + 1;
        else j += 1;
      }
    }
  }
  return -1;
}

/** Index of the `}` matching the `{` at `open`, skipping literals and comments; -1 when unbalanced. */
export function matchBrace(text, open, rust = false) {
  assert.equal(text[open], '{', 'matchBrace must start at {');
  let depth = 0;
  for (let i = open; i < text.length; i += 1) {
    const end = skipLiteral(text, i, rust);
    if (end !== -1) { i = end - 1; continue; }
    if (text[i] === '{') depth += 1;
    else if (text[i] === '}') { depth -= 1; if (depth === 0) return i; }
  }
  return -1;
}

/** First `{` after `from` that is outside literals/comments (skips generics/where clauses/arrow heads). */
function openBraceAfter(text, from, rust) {
  for (let i = from; i < text.length; i += 1) {
    const end = skipLiteral(text, i, rust);
    if (end !== -1) { i = end - 1; continue; }
    if (text[i] === '{') return i;
  }
  return -1;
}

/**
 * Extracts function `name` (Rust `fn`, TS/JS `function`, optional pub/export/async modifiers).
 * Options: occurrence (0-based), inner (body without braces), pattern (RegExp for the signature instead of name).
 */
export function extractFunction(source, name, { occurrence = 0, inner = false, pattern = null } = {}) {
  const signature = pattern
    ?? new RegExp(`(?:(?:export|pub(?:\\([a-z]+\\))?|async|default)\\s+)*(?:function\\*?\\s+${name}\\b|fn\\s+${name}\\b)`, 'g');
  const re = new RegExp(signature.source, signature.flags.includes('g') ? signature.flags : `${signature.flags}g`);
  let match = null;
  for (let n = 0; n <= occurrence; n += 1) {
    match = re.exec(source);
    assert.ok(match, `${name} occurrence ${occurrence} should exist`);
  }
  const rust = /\bfn\s/.test(match[0]);
  const open = openBraceAfter(source, match.index + match[0].length, rust);
  assert.notEqual(open, -1, `${name} should have a body`);
  const close = matchBrace(source, open, rust);
  assert.notEqual(close, -1, `${name} body should close`);
  return inner ? source.slice(open + 1, close) : source.slice(match.index, close + 1);
}

/** Brace block (inner text) following the first match of `pattern` in `source`. */
export function extractBlockAfter(source, pattern, { rust = false } = {}) {
  const match = pattern.exec(source);
  assert.ok(match, `block marker ${pattern} should exist`);
  const open = openBraceAfter(source, match.index + match[0].length, rust);
  assert.notEqual(open, -1, `${pattern} should open a block`);
  const close = matchBrace(source, open, rust);
  assert.notEqual(close, -1, `${pattern} block should close`);
  return source.slice(open + 1, close);
}

/** Body text (inside the braces) of function `name`; `occurrence` selects the nth definition. */
export function extractFunctionBody(source, name, occurrence = 0) {
  return extractFunction(source, name, { occurrence, inner: true });
}

/** Function whose signature matches `pattern` (RegExp); returns signature through closing brace. */
export function extractFunctionByPattern(source, pattern) {
  return extractFunction(source, String(pattern), { pattern });
}

/** Removes top-level `#[cfg(test)] mod name { ... }` modules (brace matched, literal aware); comments are kept. */
export function stripCfgTestModules(source) {
  const re = /#\[cfg\(test\)\]\s*mod\s+\w+\s*\{/g;
  let out = source;
  let match;
  while ((match = re.exec(out)) !== null) {
    const open = match.index + match[0].length - 1;
    const close = matchBrace(out, open, true);
    assert.notEqual(close, -1, 'cfg(test) module should close');
    out = out.slice(0, match.index) + out.slice(close + 1);
    re.lastIndex = match.index;
  }
  return out;
}
