import assert from 'node:assert/strict';
import test from 'node:test';
import { buildTerminalSuggestions, stepSuggestionIndex } from '../dist-tests/features/terminal/terminalAutocomplete.js';

const ctx = (input, extra = {}) => ({ input, sessionHistory: [], persistedHistory: [], recentDirectories: [], ...extra });
const texts = (list) => list.map((s) => s.text);

test('empty and whitespace-only input yields no suggestions even with history', () => {
  const history = { sessionHistory: ['git status'], persistedHistory: ['npm test'], recentDirectories: ['C:\\dev'] };
  assert.deepEqual(buildTerminalSuggestions(ctx('', history)), []);
  assert.deepEqual(buildTerminalSuggestions(ctx('   ', history)), []);
});

test('never suggests an entry equal to the typed input (trimmed compare)', () => {
  const out = buildTerminalSuggestions(ctx('git status', { sessionHistory: ['git status', 'git status --short'], persistedHistory: ['git status  '] }));
  assert.ok(!texts(out).some((t) => t.trim() === 'git status'));
  assert.ok(texts(out).includes('git status --short'));
  const padded = buildTerminalSuggestions(ctx('  npm test  ', { sessionHistory: ['npm test'] }));
  assert.ok(!texts(padded).some((t) => t.trim() === 'npm test'));
});

test('dedupes by text across session, persisted and catalog sources', () => {
  const out = texts(buildTerminalSuggestions(ctx('git st', { sessionHistory: ['git status'], persistedHistory: ['git status', 'git stash'] })));
  assert.equal(out.filter((t) => t === 'git status').length, 1);
  assert.equal(new Set(out).size, out.length);
});

test('history prefix matches rank before substring matches, case-insensitively', () => {
  const out = texts(buildTerminalSuggestions(ctx('status', { sessionHistory: ['git status', 'status check'] })));
  assert.ok(out.indexOf('status check') !== -1 && out.indexOf('git status') !== -1);
  assert.ok(out.indexOf('status check') < out.indexOf('git status'));
  const upper = texts(buildTerminalSuggestions(ctx('GIT S', { sessionHistory: ['git status'] })));
  assert.ok(upper.includes('git status'));
});

test('session history ranks before persisted history, each in recency order', () => {
  const out = buildTerminalSuggestions(ctx('npm r', {
    sessionHistory: ['npm run b', 'npm run a'],
    persistedHistory: ['npm run z', 'npm run y']
  }));
  const historyOnly = out.filter((s) => s.kind === 'history').map((s) => s.text);
  assert.deepEqual(historyOnly.slice(0, 4), ['npm run b', 'npm run a', 'npm run z', 'npm run y']);
  assert.equal(out[0].text, 'npm run b');
});

test('history prefix matches come before catalog completions, which come before substring history', () => {
  const out = texts(buildTerminalSuggestions(ctx('git ', { sessionHistory: ['git zzz-custom', 'echo git thing'], limit: 50 })));
  assert.equal(out[0], 'git zzz-custom');
  assert.ok(out.includes('git status'));
  assert.ok(out.includes('echo git thing'));
  assert.ok(out.indexOf('git status') < out.indexOf('echo git thing'));
});

test('git context offers the git subcommand catalog as full lines', () => {
  const out = buildTerminalSuggestions(ctx('git ', { limit: 50 }));
  for (const sub of ['status', 'add', 'commit', 'checkout', 'switch', 'pull', 'push', 'log', 'diff', 'branch', 'stash', 'restore', 'fetch', 'merge', 'rebase']) {
    assert.ok(out.some((s) => s.text === `git ${sub}` && s.kind === 'command'), `missing git ${sub}`);
  }
  assert.ok(!out.some((s) => s.text.trim() === 'git'));
});

test('git context filters the catalog by the partially typed subcommand', () => {
  const out = texts(buildTerminalSuggestions(ctx('git ch', { limit: 50 })));
  assert.ok(out.includes('git checkout'));
  assert.ok(!out.includes('git push'));
});

test('npm and pnpm contexts offer package-manager catalog lines', () => {
  const npm = texts(buildTerminalSuggestions(ctx('npm ', { limit: 50 })));
  for (const line of ['npm install', 'npm run', 'npm test', 'npm run dev', 'npm run build']) assert.ok(npm.includes(line), `missing ${line}`);
  const pnpm = texts(buildTerminalSuggestions(ctx('pnpm ', { limit: 50 })));
  for (const line of ['pnpm install', 'pnpm test', 'pnpm run dev', 'pnpm run build']) assert.ok(pnpm.includes(line), `missing ${line}`);
});

test('cd context offers cd .. and quoted recent directories (embedded quotes doubled)', () => {
  const out = buildTerminalSuggestions(ctx('cd ', { recentDirectories: ["C:\\it's here", 'C:\\dev'], limit: 50 }));
  const list = texts(out);
  assert.ok(list.includes("cd 'C:\\it''s here'"));
  assert.ok(list.includes("cd 'C:\\dev'"));
  assert.ok(list.includes('cd ..'));
  assert.ok(out.filter((s) => s.text.startsWith("cd '")).every((s) => s.kind === 'directory'));
  assert.ok(list.indexOf("cd 'C:\\it''s here'") < list.indexOf("cd 'C:\\dev'"), 'recency order preserved');
});

test('top-level catalog completes the first token', () => {
  const git = buildTerminalSuggestions(ctx('gi'));
  assert.ok(git.some((s) => s.text === 'git' && s.kind === 'command'));
  assert.ok(texts(buildTerminalSuggestions(ctx('get-c'))).includes('Get-ChildItem'));
  for (const cmd of ['cargo', 'node', 'python', 'winget', 'Set-Location', 'Remove-Item']) {
    assert.ok(texts(buildTerminalSuggestions(ctx(cmd.slice(0, 3), { limit: 50 }))).includes(cmd), `missing ${cmd}`);
  }
});

test('result count honours default limit 8 and an explicit limit', () => {
  assert.equal(buildTerminalSuggestions(ctx('git ')).length, 8);
  assert.equal(buildTerminalSuggestions(ctx('git ', { limit: 3 })).length, 3);
  const many = Array.from({ length: 30 }, (_, i) => `echo ${i}`);
  assert.equal(buildTerminalSuggestions(ctx('echo', { sessionHistory: many })).length, 8);
  assert.equal(buildTerminalSuggestions(ctx('echo', { sessionHistory: many, limit: 12 })).length, 12);
});

test('unrelated input with no matching history or catalog yields nothing', () => {
  assert.deepEqual(buildTerminalSuggestions(ctx('qqqqzzzz', { sessionHistory: ['git status'] })), []);
});

test('stepSuggestionIndex wraps in both directions and starts from none', () => {
  assert.equal(stepSuggestionIndex(-1, 1, 3), 0);
  assert.equal(stepSuggestionIndex(-1, -1, 3), 2);
  assert.equal(stepSuggestionIndex(0, 1, 3), 1);
  assert.equal(stepSuggestionIndex(2, 1, 3), 0);
  assert.equal(stepSuggestionIndex(0, -1, 3), 2);
  assert.equal(stepSuggestionIndex(2, -1, 3), 1);
  assert.equal(stepSuggestionIndex(0, 1, 1), 0);
  assert.equal(stepSuggestionIndex(0, -1, 1), 0);
});

test('stepSuggestionIndex returns -1 when there are no suggestions', () => {
  assert.equal(stepSuggestionIndex(-1, 1, 0), -1);
  assert.equal(stepSuggestionIndex(0, -1, 0), -1);
  assert.equal(stepSuggestionIndex(5, 1, 0), -1);
});
