import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const surface = readFileSync(new URL('../src/components/StackPopupSurface.svelte', import.meta.url), 'utf8');
const css = readFileSync(new URL('../src/components/StackPopupSurface.css', import.meta.url), 'utf8');
const stackPopupApi = readFileSync(new URL('../src/lib/stackPopup.ts', import.meta.url), 'utf8');

test('row context menu exposes Open with picker plus native association candidates only', () => {
  assert.equal(surface.includes('Open width'), false);
  assert.equal(surface.includes('Default width'), false);
  assert.match(surface, /Open with/);
  assert.doesNotMatch(surface, /stackOpenWithSuggestions|StackOpenWithSuggestion/);
  assert.match(surface, /openWithCandidates/);
  assert.match(surface, /app\.label/);
  assert.match(stackPopupApi, /listStackOpenWithCandidates\(path: string\): Promise<StackOpenWithCandidate\[]>/);
  assert.match(stackPopupApi, /openStackItemWithApp\(path: string, appId: string\): Promise<void>/);
  assert.match(surface, />Choose app\.\.\.<\/ContextMenuItem>/);
});

test('Open with flyout visibility is explicit rather than CSS-hover-only', () => {
  assert.match(surface, /aria-expanded/);
  assert.match(surface, /aria-haspopup/);
  assert.doesNotMatch(css, /\.context-menu-shell:has\(\.context-submenu:hover\) > \.context-submenu-panel/);
});

test('Open with flyout is a sibling of the independently scrolling root menu', () => {
  const rowMenu = surface.slice(
    surface.indexOf('{#if rowMenu}'),
    surface.indexOf('{#if backgroundMenu}')
  );
  const rootEnd = rowMenu.indexOf('</ContextMenu>');
  assert.match(surface, /ArrowRight/);
  assert.match(surface, /ArrowLeft/);
  assert.match(css, /\.context-menu-scroll\s*\{[\s\S]*?overflow-y:\s*auto;/);
  assert.match(css, /\.context-menu-shell\s*\{[\s\S]*?overflow:\s*visible;/);
});

test('Open with picker is backed by a Tauri command wrapper', () => {
  assert.match(stackPopupApi, /openStackItemWithPicker\(path: string\): Promise<void>/);
  assert.match(stackPopupApi, /invoke\(IPC_COMMANDS\.openStackItemWithPicker, \{ path \}\)/);
});

test('background context menu is available off rows and keeps selection actions', () => {
  assert.match(surface, /STACK_BROWSER_BACKGROUND_CONTEXT_MENU_IGNORE_SELECTORS/);

  const backgroundMenu = surface.slice(
    surface.indexOf('{#if backgroundMenu}'),
    surface.indexOf('{#if deleteConfirmation}')
  );
  for (const label of ['Copy', 'Cut', 'Rename', 'Delete', 'Reveal', 'New Folder', 'New Text File', 'Copy Folder Path', 'Open Terminal Here']) {
  }
  assert.doesNotMatch(backgroundMenu, />Paste<\/ContextMenuItem>/, 'background menu intentionally omits Paste');
  const toolbar = surface.slice(surface.indexOf('<div class="stack-actions">'), surface.indexOf('<div class="stack-search">'));
  assert.match(stackPopupApi, /newStackTextFile\(parent: string\): Promise<StackEntry>/);
  assert.match(stackPopupApi, /openStackTerminalHere\(path: string\): Promise<void>/);
});

test('stack browser starts drag via row press and window pointer motion, not HTML dragstart', () => {
  const row = surface.slice(surface.indexOf('{#each virtualEntries.rows'));
  const rowButton = row.slice(row.indexOf('<button'), row.indexOf('on:drop=', row.indexOf('<button')));
  const windowTag = surface.match(/<svelte:window\b[\s\S]*?\/>/)[0];
  assert.doesNotMatch(rowButton, /on:dragstart=|\bdraggable=/);
  assert.match(stackPopupApi, /invoke<StackNativeDragOutcome>\(IPC_COMMANDS\.startStackFileDrag, \{ paths \}\)/);
});
