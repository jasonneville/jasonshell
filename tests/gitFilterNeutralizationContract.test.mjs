import assert from 'node:assert/strict';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { canParsePowerShell, dumpPowerShellFile } from './support/psAst.mjs';
import { readRepoFile } from './support/repoSource.mjs';

// SEC-03 lane A: the terminal prompt git call (a PowerShell script embedded in terminal.rs) must neutralize
// repository-local filter drivers, like the Rust stack git runner does (behaviour of that runner is covered by the
// real-git tests in src-tauri/src/stack_popup/git_sec03_tests.rs). The embedded script is extracted from its Rust
// raw string and checked on the PowerShell AST (parser only, never executed).
const terminal = readRepoFile('src-tauri/src/stack_popup/terminal.rs');
const promptStart = terminal.indexOf('function prompt {');
const promptEnd = terminal.indexOf('"#', promptStart);
const psTest = (name, body) => test(name, { skip: canParsePowerShell ? false : 'PowerShell AST parse is Windows-only' }, body);

let cached;
function promptDump() {
  if (cached) return cached;
  assert.ok(promptStart >= 0 && promptEnd > promptStart, 'prompt function raw string not found in terminal.rs');
  const dir = mkdtempSync(path.join(tmpdir(), 'jasonshell-prompt-'));
  try {
    const file = path.join(dir, 'prompt.ps1');
    writeFileSync(file, terminal.slice(promptStart, promptEnd));
    cached = dumpPowerShellFile(file);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
  return cached;
}

const stringValues = (dump) => new Set(dump.strings.map((node) => node.value));
const unquote = (text) => text.replace(/^'|'$/g, '');

psTest('embedded prompt script parses and defines the prompt function', () => {
  const dump = promptDump();
  assert.deepEqual(dump.errors, []);
  assert.deepEqual(dump.functions, ['prompt']);
});

psTest('prompt integration enumerates repo-local filter drivers by scope', () => {
  const dump = promptDump();
  const discovery = dump.commands.filter((command) => command.name === 'git' && command.elements.includes('--show-scope'));
  assert.equal(discovery.length, 1, 'one git config --show-scope discovery call');
  assert.equal(discovery[0].elements.includes('config'), true);
  assert.equal(stringValues(dump).has('^filter\\.'), true, 'prompt must enumerate filter.* keys');
  // Only local and worktree scopes are neutralized; every other scope is skipped.
  const scopeSkips = dump.binary.filter((node) => node.left === '$p[0]' && node.operator === 'Ine').map((node) => unquote(node.right));
  assert.deepEqual(scopeSkips.sort(), ['local', 'worktree']);
});

psTest('prompt integration passes empty clean/smudge/process and required=false overrides', () => {
  const values = stringValues(promptDump());
  for (const suffix of ['.clean=', '.smudge=', '.process=', '.required=false']) assert.equal(values.has(suffix), true, `prompt must override filter.<name>${suffix}`);
  assert.equal(values.has('filter.$n$s'), true, 'overrides are named per discovered driver');
});

psTest('prompt integration keeps the existing hardening', () => {
  const values = stringValues(promptDump());
  for (const pair of ['core.fsmonitor=false', 'protocol.ext.allow=never', 'core.untrackedCache=false', 'diff.external=', 'core.pager=cat']) {
    assert.equal(values.has(pair), true, `${pair} must remain`);
  }
});

psTest('prompt unsafe-name check rejects double quote and backslash as well as whitespace/=/control', () => {
  const checks = promptDump().binary.filter((node) => node.left === '$n' && node.operator === 'Imatch');
  assert.equal(checks.length, 1, 'prompt must test the filter name with one -match character class');
  const unsafe = new RegExp(unquote(checks[0].right), 'u');
  for (const name of [' ', 'a b', '\t', '\n', '=', 'a=b', '\u0007', '"', 'a"b', '\\', 'a\\b']) assert.equal(unsafe.test(name), true, `${JSON.stringify(name)} must be rejected`);
  for (const name of ['lfs', 'my-driver.v2', 'git_crypt']) assert.equal(unsafe.test(name), false, `${name} must be accepted`);
});
