// Search audit SB-11 / FE-08 (Lane F2), RED until implemented. Panel half of "selection as a tiny event":
// the top bar (the single safety authority) sends `search-panel:selection` = { sequence, index, recordKey } to the panel; the panel
// applies it only when `sequence` equals the sequence of the payload it currently shows and the row at `index` has that recordKey.
// Seam: EVENTS.searchPanelSelection = "search-panel:selection" (new, Rust -> panel, label-targeted via ipc::emit::to_label).
import { render, waitFor, within } from '@testing-library/svelte';
import { beforeEach, expect, it, vi } from 'vitest';
import SearchPanelSurface from '../../src/components/SearchPanelSurface.svelte';
import { tauriMocks } from './setup';
import type { SearchPanelPayload, SearchPanelResult } from '../../src/lib/searchPanel';

const SELECTION_EVENT = 'search-panel:selection';
const rows: SearchPanelResult[] = ['alpha', 'bravo', 'charlie', 'delta'].map((name) => ({
  id: `file:${name}`, providerId: 'everything', kind: 'file', title: name, subtitle: `C:\\data\\${name}`, terms: '', priority: 0, recordKey: `rk:${name}`
}));

let handlers: Map<string, (event: { payload: unknown }) => void>;
beforeEach(() => { handlers = new Map(); });

async function mountPanel(payload: SearchPanelPayload) {
  const tauri = tauriMocks();
  tauri.listen.mockImplementation(async (name: string, callback: (event: { payload: unknown }) => void) => { handlers.set(name, callback); return vi.fn(); });
  tauri.invoke.mockImplementation(async (command: string) => (command === 'get_search_panel_payload' ? payload : null));
  HTMLElement.prototype.scrollIntoView = vi.fn();
  const view = render(SearchPanelSurface);
  const list = view.getByRole('listbox', { name: 'Search results' });
  await waitFor(() => expect(within(list).getAllByRole('option').length).toBe(rows.length));
  const selectedTitle = () => within(list).getAllByRole('option').find((option) => option.getAttribute('aria-selected') === 'true')?.querySelector('strong')?.textContent ?? null;
  return { view, tauri, selectedTitle };
}

const base = (extra: Partial<SearchPanelPayload> = {}): SearchPanelPayload => ({
  query: 'a', results: rows, selectedIndex: 0, statusMessage: 'Showing search results', presentation: 'centered', phase: 'complete', sequence: 10, ...extra
});

it('the panel subscribes to the selection event', async () => {
  await mountPanel(base());
  await waitFor(() => expect(handlers.has(SELECTION_EVENT)).toBe(true));
});

it('a selection event for the current sequence moves the highlight without a payload', async () => {
  const { selectedTitle } = await mountPanel(base());
  await waitFor(() => expect(handlers.has(SELECTION_EVENT)).toBe(true));
  expect(selectedTitle()).toBe('alpha');
  handlers.get(SELECTION_EVENT)!({ payload: { sequence: 10, index: 2, recordKey: 'rk:charlie' } });
  await waitFor(() => expect(selectedTitle()).toBe('charlie'));
  handlers.get(SELECTION_EVENT)!({ payload: { sequence: 10, index: 1, recordKey: 'rk:bravo' } });
  await waitFor(() => expect(selectedTitle()).toBe('bravo'));
});

it('a stale-sequence selection event is ignored (older and newer than the shown payload)', async () => {
  const { selectedTitle } = await mountPanel(base());
  await waitFor(() => expect(handlers.has(SELECTION_EVENT)).toBe(true));
  handlers.get(SELECTION_EVENT)!({ payload: { sequence: 9, index: 3, recordKey: 'rk:delta' } });
  handlers.get(SELECTION_EVENT)!({ payload: { sequence: 11, index: 3, recordKey: 'rk:delta' } });
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(selectedTitle(), 'rows of another sequence must not be selected by index').toBe('alpha');
});

it('a selection whose recordKey does not match the row at that index is ignored (no wrong-row highlight)', async () => {
  const { selectedTitle } = await mountPanel(base());
  await waitFor(() => expect(handlers.has(SELECTION_EVENT)).toBe(true));
  handlers.get(SELECTION_EVENT)!({ payload: { sequence: 10, index: 2, recordKey: 'rk:somethingelse' } });
  handlers.get(SELECTION_EVENT)!({ payload: { sequence: 10, index: 99, recordKey: 'rk:charlie' } });
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(selectedTitle()).toBe('alpha');
});

it('a later full payload still wins over an earlier selection event (payload carries its own selectedIndex)', async () => {
  const { selectedTitle } = await mountPanel(base());
  await waitFor(() => expect(handlers.has(SELECTION_EVENT)).toBe(true));
  handlers.get(SELECTION_EVENT)!({ payload: { sequence: 10, index: 3, recordKey: 'rk:delta' } });
  await waitFor(() => expect(selectedTitle()).toBe('delta'));
  handlers.get('search-panel:update')!({ payload: base({ sequence: 12, selectedIndex: 1 }) });
  await waitFor(() => expect(selectedTitle()).toBe('bravo'));
});
