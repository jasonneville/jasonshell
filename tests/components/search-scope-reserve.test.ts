import type { RenderResult } from '@testing-library/svelte';
import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import SearchPanelSurface from '../../src/components/SearchPanelSurface.svelte';
import { isSearchResult, searchEngineResultToPanelResult, type SearchResult } from '../../src/lib/searchEngine';
import type { SearchPanelPayload, SearchPanelResult } from '../../src/lib/searchPanel';
import actionFixture from '../fixtures/search-actions.json';
import { tauriMocks } from './setup';

// ACC-07 (scope filtering after the global 50-row cut): Rust returns the top N plus a per-scope reserve; rows beyond N carry
// `reserve: true`. "All" renders only non-reserve rows; a specific scope renders its rows from the top N AND the reserve, in
// Rust order. Navigation, activation and folder pinning behave on reserve rows exactly like on normal rows, always with the
// ORIGINAL result index and record key. RED until the `reserve` field is part of the TS contract and the panel honors it.

const flushRelay = () => new Promise<void>((resolve) => setTimeout(resolve, 0));
const popoverDescriptors = ['showPopover', 'hidePopover'].map(name => [name, Object.getOwnPropertyDescriptor(HTMLElement.prototype, name)] as const);
beforeEach(() => {
  // Same jsdom popover shim as search-panel.test.ts (jsdom has no show/hidePopover).
  if (typeof HTMLElement.prototype.showPopover === 'function') return;
  for (const [name, display, state] of [['showPopover', 'block', 'open'], ['hidePopover', 'none', 'closed']] as const) {
    Object.defineProperty(HTMLElement.prototype, name, { configurable: true, value(this: HTMLElement) {
      this.style.display = display;
      this.dispatchEvent(Object.assign(new Event('toggle'), { newState: state }));
    } });
  }
});
afterEach(() => {
  for (const [name, descriptor] of popoverDescriptors) {
    if (descriptor) Object.defineProperty(HTMLElement.prototype, name, descriptor);
    else Reflect.deleteProperty(HTMLElement.prototype, name);
  }
});

// ---- wire contract -------------------------------------------------------------------------------------------

const engineRow = (overrides: Record<string, unknown> = {}): SearchResult => ({
  id: 'folder:f1', providerId: 'local', kind: 'folder', title: 'alpha dir', path: 'C:\\data\\alpha dir',
  action: actionFixture.actions.openFolder, terms: [], aliases: [], score: 300, matchReason: 'prefix', recordKey: 'rk:f1',
  ...overrides
}) as unknown as SearchResult;

it('carries reserve from the engine row to the panel row (and leaves normal rows unflagged)', () => {
  const reserve = searchEngineResultToPanelResult(engineRow({ reserve: true }));
  expect((reserve as SearchPanelResult & { reserve?: boolean }).reserve).toBe(true);
  const normal = searchEngineResultToPanelResult(engineRow());
  expect(Boolean((normal as SearchPanelResult & { reserve?: boolean }).reserve)).toBe(false);
  const explicitFalse = searchEngineResultToPanelResult(engineRow({ reserve: false }));
  expect(Boolean((explicitFalse as SearchPanelResult & { reserve?: boolean }).reserve)).toBe(false);
});

it('validates the optional reserve flag: boolean or absent only', () => {
  expect(isSearchResult(engineRow())).toBe(true);
  expect(isSearchResult(engineRow({ reserve: true }))).toBe(true);
  expect(isSearchResult(engineRow({ reserve: false }))).toBe(true);
  for (const bad of ['yes', 1, null, {}]) {
    expect(isSearchResult(engineRow({ reserve: bad })), `reserve: ${JSON.stringify(bad)}`).toBe(false);
  }
});

// ---- panel behavior ----------------------------------------------------------------------------------------------

type Spec = { id: string; kind: SearchPanelResult['kind']; title: string; providerId: string; recordKey: string; path?: string; reserve?: boolean };
// Rust order: the top N first (indices 0-3), then reserve rows (4-9) in global rank order.
const specs: Spec[] = [
  { id: 'a1', kind: 'app', title: 'Alpha App 1', providerId: 'apps', recordKey: 'app:a1' },
  { id: 'a2', kind: 'app', title: 'Alpha App 2', providerId: 'apps', recordKey: 'app:a2' },
  { id: 's1', kind: 'setting', title: 'Alpha Setting', providerId: 'settings', recordKey: 'setting:s1' },
  { id: 'e1', kind: 'file', title: 'Alpha File', providerId: 'everything', recordKey: 'everything:file:e1' },
  { id: 'a3', kind: 'app', title: 'Alpha App 3', providerId: 'apps', recordKey: 'app:a3', reserve: true },
  { id: 'f2', kind: 'folder', title: 'Alpha Local Folder', providerId: 'local', recordKey: 'folder:f2', path: 'C:\\work\\alpha', reserve: true },
  { id: 'f3', kind: 'folder', title: 'Alpha Indexed Folder', providerId: 'everything', recordKey: 'everything:folder:f3', path: 'C:\\indexed\\alpha', reserve: true },
  { id: 'w1', kind: 'window', title: 'Alpha Window', providerId: 'openWindows', recordKey: 'window:w1', reserve: true },
  { id: 'c1', kind: 'command', title: 'Alpha Command', providerId: 'commands', recordKey: 'command:c1', reserve: true },
  { id: 'e2', kind: 'file', title: 'Alpha Notes', providerId: 'everything', recordKey: 'everything:file:e2', reserve: true }
];
const results = specs.map((spec) => ({ subtitle: '', terms: '', priority: 0, ...spec })) as SearchPanelResult[];

async function mount(presentation: 'centered' | 'anchored' = 'centered', selectedIndex = 0) {
  const tauri = tauriMocks();
  let deliver!: (event: { payload: SearchPanelPayload }) => void;
  const payload: SearchPanelPayload = { query: 'alpha', results, selectedIndex, statusMessage: '', presentation, phase: 'complete', sequence: 5 };
  tauri.listen.mockImplementation(async (_event, callback) => { deliver = callback; return vi.fn(); });
  tauri.invoke.mockImplementation(async (command) => command === 'get_search_panel_payload' ? payload : null);
  HTMLElement.prototype.scrollIntoView = vi.fn();
  const view = render(SearchPanelSurface);
  await waitFor(() => expect(within(view.getByRole('listbox', { name: 'Search results' })).getAllByRole('option').length).toBeGreaterThan(0));
  return { view, tauri, refresh: (changes: Partial<SearchPanelPayload> = {}) => deliver({ payload: { ...payload, ...changes } }) };
}

async function chooseScope(view: RenderResult<any>, label: string) {
  const trigger = view.getByRole('combobox', { name: 'Search scope' });
  await fireEvent.click(trigger);
  await waitFor(() => expect(trigger.getAttribute('aria-expanded')).toBe('true'));
  const popup = document.getElementById(trigger.getAttribute('aria-controls')!)!;
  await fireEvent.click(within(popup).getByRole('option', { name: label }));
  await waitFor(() => expect(trigger.getAttribute('aria-expanded')).toBe('false'));
}

const shownTitles = (view: RenderResult<any>) => within(view.getByRole('listbox', { name: 'Search results' }))
  .queryAllByRole('option').map((row) => row.querySelector('strong')?.textContent ?? row.textContent ?? '');
const emitted = (tauri: ReturnType<typeof tauriMocks>, event: string) => tauri.emitTo.mock.calls.filter((args) => args[1] === event).map((args) => args[2]);

it('All renders only non-reserve rows', async () => {
  const { view } = await mount();
  expect(shownTitles(view)).toEqual(['Alpha App 1', 'Alpha App 2', 'Alpha Setting', 'Alpha File']);
});

it.each([
  ['Apps', ['Alpha App 1', 'Alpha App 2', 'Alpha App 3']],
  ['Windows', ['Alpha Window']],
  ['Settings', ['Alpha Setting']],
  ['Folders', ['Alpha Local Folder', 'Alpha Indexed Folder']],
  ['Commands', ['Alpha Command']],
  ['Everything', ['Alpha File', 'Alpha Indexed Folder', 'Alpha Notes']]
])('%s scope shows its rows from the top N and the reserve, in Rust order', async (scope, titles) => {
  const { view, tauri } = await mount();
  await chooseScope(view, scope);
  expect(shownTitles(view)).toEqual(titles);
  await flushRelay();
  expect(emitted(tauri, 'search-panel:query'), 'a scope change never re-queries').toHaveLength(0);
  await chooseScope(view, 'All');
  expect(shownTitles(view)).toEqual(['Alpha App 1', 'Alpha App 2', 'Alpha Setting', 'Alpha File']);
});

it('a scope with rows only in the reserve is not empty and shows no empty state', async () => {
  const { view } = await mount();
  await chooseScope(view, 'Folders');
  expect(shownTitles(view)).toHaveLength(2);
  expect(view.queryByText('No search results matched')).toBeNull();
});

it('activating a reserve row sends its original result index and record key', async () => {
  const { view, tauri } = await mount();
  await chooseScope(view, 'Folders');
  const input = view.getByRole('combobox', { name: 'Search Everything' });
  // The backend selection (index 0) is hidden; Enter activates the first selectable visible row, a reserve row.
  await fireEvent.keyDown(input, { key: 'Enter' });
  await flushRelay();
  expect(emitted(tauri, 'search-panel:activate')[0]).toMatchObject({ id: 'f2', resultIndex: 5, recordKey: 'folder:f2' });
  await fireEvent.click(within(view.getByRole('listbox', { name: 'Search results' })).getAllByRole('option')[1]);
  await flushRelay();
  expect(emitted(tauri, 'search-panel:select').at(-1)).toMatchObject({ id: 'f3', resultIndex: 6, recordKey: 'everything:folder:f3' });
});

it('ArrowDown and ArrowUp walk the scope across the top-N/reserve boundary in Rust order', async () => {
  // The backend selection is the last top-N app (index 1); the next Apps row is the reserve app at index 4.
  const { view, tauri } = await mount('centered', 1);
  await chooseScope(view, 'Apps');
  const input = view.getByRole('combobox', { name: 'Search Everything' });
  await fireEvent.keyDown(input, { key: 'ArrowDown' });
  await flushRelay();
  expect(emitted(tauri, 'search-panel:select').at(-1)).toMatchObject({ resultIndex: 4, recordKey: 'app:a3' });
});

it('ArrowUp from a reserve row returns to the last top-N row of the scope', async () => {
  const { view, tauri } = await mount('centered', 4);
  await chooseScope(view, 'Apps');
  await fireEvent.keyDown(view.getByRole('combobox', { name: 'Search Everything' }), { key: 'ArrowUp' });
  await flushRelay();
  expect(emitted(tauri, 'search-panel:select').at(-1)).toMatchObject({ resultIndex: 1, recordKey: 'app:a2' });
});

it('Ctrl+Enter pins a reserve folder by its path', async () => {
  const { view, tauri } = await mount();
  await chooseScope(view, 'Folders');
  const input = view.getByRole('combobox', { name: 'Search Everything' });
  await fireEvent.keyDown(input, { key: 'Enter', ctrlKey: true });
  await flushRelay();
  expect(emitted(tauri, 'search-panel:pin-folder')).toEqual(['C:\\work\\alpha']);
});

it('in All, a backend selection on a hidden reserve row falls back to the first visible row, never the reserve row', async () => {
  const { view, tauri } = await mount('centered', 5);
  const input = view.getByRole('combobox', { name: 'Search Everything' });
  await fireEvent.keyDown(input, { key: 'Enter' });
  await flushRelay();
  expect(emitted(tauri, 'search-panel:activate')[0]).toMatchObject({ id: 'a1', resultIndex: 0 });
  await fireEvent.keyDown(input, { key: 'Enter', ctrlKey: true });
  await flushRelay();
  expect(emitted(tauri, 'search-panel:pin-folder'), 'hidden reserve folder is never pinned from All').toHaveLength(0);
});

it('the scope survives a payload refresh and keeps showing reserve rows', async () => {
  const { view, refresh } = await mount();
  await chooseScope(view, 'Folders');
  refresh({ sequence: 6 });
  await waitFor(() => expect(shownTitles(view)).toEqual(['Alpha Local Folder', 'Alpha Indexed Folder']));
});

it('anchored presentation (no scope picker) also hides reserve rows', async () => {
  const { view } = await mount('anchored');
  expect(view.queryByRole('combobox', { name: 'Search scope' })).toBeNull();
  expect(shownTitles(view)).toEqual(['Alpha App 1', 'Alpha App 2', 'Alpha Setting', 'Alpha File']);
});
