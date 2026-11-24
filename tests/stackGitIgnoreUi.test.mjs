import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readRepoFile } from './support/repoSource.mjs';
import { readGitPanelSources } from './support/gitPanelSource.mjs';

const panel = readGitPanelSources();
const popup = readRepoFile('src/components/StackPopupSurface.svelte');
const dialog = readRepoFile('src/components/StackConfirmDialog.svelte');

// The ignore helpers live in the compiled lib module (they used to be a component module script).
function importPanelHelpers() {
  return import('../dist-tests/lib/stackGitPanelState.js');
}

test('gitignore hierarchy normalizes separators, excludes repo root, and defaults exact file', async () => {
  const { stackGitIgnoreChoices, canStackGitIgnoreEntry } = await importPanelHelpers();
  assert.deepEqual(stackGitIgnoreChoices('C:\\repo', 'src\\generated/out.log'), [
    { relativePath: 'src', absolutePath: 'C:\\repo\\src', kind: 'folder' },
    { relativePath: 'src/generated', absolutePath: 'C:\\repo\\src\\generated', kind: 'folder' },
    { relativePath: 'src/generated/out.log', absolutePath: 'C:\\repo\\src\\generated\\out.log', kind: 'file' }
  ]);
  assert.equal(canStackGitIgnoreEntry({ status: 'untracked', unstaged: true }), true);
  assert.equal(canStackGitIgnoreEntry({ status: 'untracked', unstaged: false }), false);
  assert.equal(canStackGitIgnoreEntry({ status: 'modified', unstaged: true }), false);
});

test('untracked Changes rows expose isolated right-click ignore flow and authoritative refresh', () => {
  // The flow itself is behaviour: tests/components/git-panel-changes.test.ts ("git panel: ignore flow").
  assert.match(panel, /oncontextmenu=\{staged \? undefined : \(event\) => contextMenu\(event, entry\)\}/);
  assert.match(panel, /event\.preventDefault\(\);\s*event\.stopPropagation\(\);\s*status\.openIgnoreMenu\(event, entry\)/);
  assert.match(panel, />Add to \.gitignore</);
  assert.match(panel, /this\.selectedIgnorePath = choices\[choices\.length - 1\]\.absolutePath/);
  assert.match(panel, /\.stackGitIgnorePath\(core\.folderPath, this\.selectedIgnorePath\)/);
  assert.match(panel, /await this\.refreshAfterMutation\(\)/);
  assert.match(panel, /window\.innerWidth[\s\S]*window\.innerHeight/);
});

test('shared Stack confirmation dialog owns modal a11y and both Stack surfaces use it', () => {
  assert.ok(dialog, 'shared StackConfirmDialog must exist');
  assert.match(dialog, /role="alertdialog"/);
  assert.match(dialog, /aria-modal="true"/);
  assert.match(dialog, /event\.key !== 'Tab'/);
  assert.match(dialog, /event\.key === 'Escape'/);
  assert.match(dialog, /initialFocus/);
  assert.match(dialog, /returnFocus/);
  assert.match(panel, /<StackConfirmDialog/);
  assert.match(popup, /<StackConfirmDialog/);
  assert.doesNotMatch(panel, /class="stack-git-confirm-dialog"/);
  assert.doesNotMatch(popup, /class="delete-confirm-dialog"/);
});

test('shared confirmation focus trap discovers visible enabled descendants in DOM order', () => {
  assert.match(dialog, /input:not\(\[type="hidden"\]\)/);
  assert.match(dialog, /control\.disabled/);
  assert.match(dialog, /element\.matches\(':disabled'\)/);
  assert.match(dialog, /element\.getClientRects\(\)\.length/);
  assert.doesNotMatch(dialog, /const focusables = \[cancelButton, confirmButton\]/);
  assert.match(panel, /<input type="radio" name="stack-git-ignore-target"/);
});
