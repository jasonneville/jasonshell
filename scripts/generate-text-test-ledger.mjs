// Generates the table section of docs/testing/text-test-ledger.md from the static analysis in
// tests/support/textAssertionAnalysis.mjs. Usage: node scripts/generate-text-test-ledger.mjs [--check]
// The hand-written parts of the ledger (policy, removals) live outside the GENERATED markers.
import { existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { REPO_ROOT, analyseAll, countTests } from '../tests/support/textAssertionAnalysis.mjs';

export const LEDGER_PATH = join(REPO_ROOT, 'docs', 'testing', 'text-test-ledger.md');
export const FRAGMENTS_DIR = join(REPO_ROOT, 'docs', 'testing', 'ledger-fragments');
const FRAG_BEGIN = '<!-- BEGIN FRAGMENTS -->';
const FRAG_END = '<!-- END FRAGMENTS -->';
const BEGIN = '<!-- BEGIN GENERATED TABLE -->';
const END = '<!-- END GENERATED TABLE -->';

// Classes: invariant (keep, convert to structured parse), behaviour (no source-text assertions),
// behaviour-candidate (source-text today; replace with behaviour test), obsolete (remove with owner approval).
const INVARIANT = /capabilit|permission|secret|safety|acl|boundary|hardening|tier0|tier1|crash|lock|manifest|subsystem|workflow|hygiene|guard|registry|parity|contractsSettings|distTests|ratchet|weeklyHealth|validation|diagnostics/i;
const OVERRIDES = {
  'loadingSpinnerConceptsPage.test.mjs': ['obsolete', 'Asserts the content of a design-experiment concept page (public/loading-spinner-concepts.html); remove together with the experiment (BLD-10).'],
  'taskbarSmokeScript.test.mjs': ['invariant', 'Smoke-script argument/consent gating; keep, convert to parsing the script params.'],
  'searchOverhaulPhase0.test.mjs': ['behaviour-candidate', 'Phase-named; split by feature into search ranking/state behaviour tests when touched.'],
  'searchOverhaulPhase6.test.mjs': ['behaviour-candidate', 'Phase-named; merge into search behaviour tests.'],
  'searchTypingFreezePhase1.test.mjs': ['behaviour-candidate', 'Phase-named; the controller behaviour is already covered by compiled searchUxState tests.'],
  'backendBlockingLockBoundaries.test.mjs': ['invariant', 'Lock/spawn_blocking boundaries; move to clippy await_holding_* plus Rust unit tests (TST-02).'],
  'backendBlockingLockBoundariesP6.test.mjs': ['invariant', 'Lock/spawn_blocking boundaries; move to clippy await_holding_* plus Rust unit tests (TST-02).'],
  'stackGitPanelRedContract.test.mjs': ['behaviour-candidate', 'Largest single file; panel behaviour belongs in component tests (stack-git-*.test.ts).'],
  'stackPopupGitStatus.test.mjs': ['behaviour-candidate', 'Rust git status contract; replace with Rust unit tests over porcelain fixtures.'],
  'persistentTerminalPanel.test.mjs': ['behaviour-candidate', 'Terminal panel wiring; terminal-panel-status / terminal-retention component tests cover part of it.'],
  'stackBrowserTerminal.test.mjs': ['behaviour-candidate', 'Terminal wiring; covered progressively by terminal component tests.'],
  'commandPanelWiring.test.mjs': ['behaviour-candidate', 'IPC/name wiring; replaced by the generated bindings drift check once src/ipc/bindings.ts lands.'],
  'meltMigrationWiring.test.mjs': ['behaviour-candidate', 'Pins import spelling; component tests assert role/label behaviour.'],
  'windowsCiWorkflow.test.mjs': ['invariant', 'CI workflow shape (triggers, required gates).'],
  'validationRunner.test.mjs': ['behaviour', 'Runner behaviour with injected spawn.'],
};

/** Fragment files: [{ name, text }] sorted by name (README excluded). */
export function readFragments(dir = FRAGMENTS_DIR) {
  if (!existsSync(dir)) return [];
  return readdirSync(dir).filter((f) => f.endsWith('.md') && f.toLowerCase() !== 'readme.md').sort().map((name) => ({ name, text: readFileSync(join(dir, name), 'utf8').split(String.fromCharCode(13)).join('') }));
}

const CLASSIFY = /<!-- classify: ([\w.-]+\.test\.mjs) \| ([\w-]+) \| ([^>]*?) -->/g;

export function fragmentClassifications(fragments = readFragments()) {
  const out = {};
  for (const { text } of fragments) for (const m of text.matchAll(CLASSIFY)) out[m[1]] = [m[2], m[3]];
  return out;
}

export function renderFragments(fragments = readFragments()) {
  const nl = String.fromCharCode(10);
  const body = fragments.length
    ? fragments.map(({ name, text }) => ['### ' + name, '', text.trim(), ''].join(nl)).join(nl)
    : '_No fragments._' + nl;
  return [FRAG_BEGIN, '', body, FRAG_END].join(nl);
}


export function classify(file, count) {
  const fromFragment = fragmentClassifications()[file];
  if (fromFragment) return fromFragment;
  if (OVERRIDES[file]) return OVERRIDES[file];
  if (count === 0) return ['behaviour', ''];
  if (INVARIANT.test(file)) return ['invariant', 'Safety/ownership/build invariant; keep and convert to structured parsing where possible.'];
  return ['behaviour-candidate', 'Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting.'];
}

export function buildRows() {
  const { files, total } = analyseAll();
  const rows = Object.entries(files).map(([file, { count }]) => {
    const text = readFileSync(join(REPO_ROOT, 'tests', file), 'utf8');
    const [klass, note] = classify(file, count);
    return { file, klass, textAssertions: count, tests: countTests(text), note };
  });
  return { rows, total };
}

export function renderTable() {
  const { rows, total } = buildRows();
  const byClass = {};
  for (const r of rows) {
    byClass[r.klass] ??= { files: 0, assertions: 0 };
    byClass[r.klass].files += 1;
    byClass[r.klass].assertions += r.textAssertions;
  }
  const lines = [
    BEGIN,
    '',
    '_Generated by `npm run docs:ledger`. Do not edit by hand._',
    '',
    `Total test files: ${rows.length}. Total source-text assertions (ratchet metric): ${total}.`,
    '',
    '| Class | Files | Source-text assertions |',
    '|---|---:|---:|',
    ...Object.entries(byClass).sort().map(([k, v]) => `| ${k} | ${v.files} | ${v.assertions} |`),
    '',
    '| File | Class | Source-text assertions | Test cases | Note |',
    '|---|---|---:|---:|---|',
    ...rows.map((r) => `| ${r.file} | ${r.klass} | ${r.textAssertions} | ${r.tests} | ${r.note} |`),
    '',
    END,
  ];
  return lines.join('\n');
}

export function listedFiles(ledgerText) {
  const start = ledgerText.indexOf(BEGIN);
  const end = ledgerText.indexOf(END);
  if (start < 0 || end < 0) return null;
  return [...ledgerText.slice(start, end).matchAll(/^\| ([\w.-]+\.test\.mjs) \|/gm)].map((m) => m[1]);
}

export function applyTable(ledgerText) {
  const start = ledgerText.indexOf(BEGIN);
  const end = ledgerText.indexOf(END);
  if (start < 0 || end < 0) throw new Error('ledger markers missing');
  let out = ledgerText.slice(0, start) + renderTable() + ledgerText.slice(end + END.length);
  const fs = out.indexOf(FRAG_BEGIN);
  const fe = out.indexOf(FRAG_END);
  if (fs >= 0 && fe >= 0) out = out.slice(0, fs) + renderFragments() + out.slice(fe + FRAG_END.length);
  return out;
}

if (process.argv[1]?.endsWith('generate-text-test-ledger.mjs')) {
  const current = readFileSync(LEDGER_PATH, 'utf8');
  const next = applyTable(current);
  if (process.argv.includes('--check')) {
    if (next !== current) { console.log('text-test-ledger.md is stale: run npm run docs:ledger'); process.exitCode = 1; } else console.log('ledger up to date');
  } else {
    writeFileSync(LEDGER_PATH, next);
    console.log('ledger written');
  }
}
