// Search audit SB-11 / FE-08 (Lane F2), RED until implemented. Top-bar half of "selection as a tiny event".
// Contract: moving the selection with arrow keys does NOT republish all rows (`publish_search_panel`); it invokes the new async
// command `publish_search_panel_selection` with `{ selection: { sequence, index, recordKey } }`. Rust relays it to the panel as
// `search-panel:selection` (label-targeted). The top bar stays the safety authority: Enter after arrows activates the selected row.
// Also: a panel click (`search-panel:select`) uses the same tiny event.
import { fireEvent, render, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import actionFixture from '../fixtures/search-actions.json';
import { createShellFeed } from '../support/settingsFeed';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/window', async () => {
  const { tauriMocks } = await import('./setup');
  return { getCurrentWindow: () => ({ label: 'top-bar', listen: tauriMocks().listen, onDragDropEvent: vi.fn().mockResolvedValue(vi.fn()) }) };
});
vi.mock('@tauri-apps/api/webviewWindow', async () => {
  const { tauriMocks } = await import('./setup');
  return { getCurrentWebviewWindow: () => ({ label: 'top-bar',
    listen: (name: string, callback: (event: { payload: unknown }) => void) =>
      tauriMocks().listen(name, callback, { target: { kind: 'WebviewWindow', label: 'top-bar' } }) }) };
});

type Handler = (event: { payload: unknown }) => void;
type Row = Record<string, unknown>;
const generatedAt = '2026-11-23T10:00:00.000Z';
const row = (name: string): Row => ({
  id: `file:${name}`, providerId: 'everything', kind: 'file', title: name, subtitle: `C:\\data\\${name}`, path: `C:\\data\\${name}`,
  terms: [], aliases: [], score: 100, matchReason: 'prefix', recordKey: `rk:${name}`, action: actionFixture.actions.openFile
});
const FILES = ['alpha', 'bravo', 'charlie', 'delta'].map(row);

let handlers: Map<string, Handler>;
beforeEach(() => { handlers = new Map(); });
afterEach(() => { vi.unstubAllGlobals(); });

async function mountSearch(query: string) {
  const tauri = tauriMocks();
  tauri.listen.mockImplementation(async (name: string, callback: Handler) => { handlers.set(name, callback); return vi.fn(); });
  const feed = createShellFeed({ settings: { ui: { searchMode: 'centeredHotkey', lockTopBarHeight: true }, search: {}, quickCommands: { entries: [], history: [] } } });
  tauri.invoke.mockImplementation(feed.wrap(async (command: string, args?: { request?: { query: string; sequence: number } }) => {
    if (command === 'search_engine') {
      const request = args!.request!;
      return { query: request.query, sequence: request.sequence, results: FILES, providerTimings: [], health: [], generatedAt };
    }
    return [];
  }, 'top-bar') as never);
  const view = render(TopBar);
  await fireEvent.click(await view.findByRole('button', { name: 'Open search' }));
  await waitFor(() => expect(handlers.has('search-panel:query')).toBe(true));
  handlers.get('search-panel:query')!({ payload: { query, inputSequence: 1 } });
  await waitFor(() => expect(publishes(tauri).at(-1)?.results?.length).toBe(FILES.length));
  return { view, tauri };
}

type Published = { sequence?: number; selectedIndex: number; results: Array<{ id: string }> };
const publishes = (tauri: ReturnType<typeof tauriMocks>) =>
  tauri.invoke.mock.calls.filter(([name]) => name === 'publish_search_panel').map(([, args]) => args?.payload as Published);
const selections = (tauri: ReturnType<typeof tauriMocks>) =>
  tauri.invoke.mock.calls.filter(([name]) => name === 'publish_search_panel_selection')
    .map(([, args]) => args?.selection as { sequence: number; index: number; recordKey?: string });
const key = (name: string) => handlers.get('search-panel:key')!({ payload: name });

it('five arrow presses send five tiny selection events and ZERO further full payloads', async () => {
  const { tauri } = await mountSearch('a');
  const initialPayloads = publishes(tauri);
  const initialSequence = initialPayloads.at(-1)!.sequence!;
  const fullBefore = initialPayloads.length;
  for (const k of ['ArrowDown', 'ArrowDown', 'ArrowDown', 'ArrowUp', 'ArrowDown']) key(k);
  await waitFor(() => expect(selections(tauri)).toHaveLength(5));
  expect(publishes(tauri), 'no republish of all rows per arrow key').toHaveLength(fullBefore);
  expect(selections(tauri).map((s) => s.index)).toEqual([1, 2, 3, 2, 3]);
  expect(selections(tauri).map((s) => s.recordKey)).toEqual(['rk:bravo', 'rk:charlie', 'rk:delta', 'rk:charlie', 'rk:delta']);
  expect(new Set(selections(tauri).map((s) => s.sequence))).toEqual(new Set([initialSequence]));
});

it('Enter after arrow selection activates the selected row (top bar remains the activation authority)', async () => {
  const { tauri } = await mountSearch('a');
  key('ArrowDown'); key('ArrowDown');
  await waitFor(() => expect(selections(tauri)).toHaveLength(2));
  key('Enter');
  await waitFor(() => {
    const opened = tauri.invoke.mock.calls.filter(([name]) => name === 'open_shell_path');
    expect(opened.at(-1)?.[1]?.path).toBe('C:\\data\\charlie');
  });
});

it('selecting a row by pointer in the panel also sends the tiny event, not a full payload', async () => {
  const { tauri } = await mountSearch('a');
  const fullBefore = publishes(tauri).length;
  handlers.get('search-panel:select')!({ payload: { id: 'file:charlie', recordKey: 'rk:charlie', resultIndex: 2 } });
  await waitFor(() => expect(selections(tauri).at(-1)?.index).toBe(2));
  expect(publishes(tauri)).toHaveLength(fullBefore);
});

it('a status-only or results change still republishes the full payload (only pure selection is slimmed)', async () => {
  const { tauri } = await mountSearch('a');
  const fullBefore = publishes(tauri).length;
  handlers.get('search-panel:query')!({ payload: { query: 'al', inputSequence: 2 } });
  await waitFor(() => expect(publishes(tauri).length).toBeGreaterThan(fullBefore));
});
