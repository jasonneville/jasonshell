// Tier 3 item 6 decision: a search activation hides the panel immediately (no exit motion), a plain dismissal does not.
// A result or action that ran starts a program or hands the foreground to another window; the exit motion would keep the
// panel foreground for up to 140 ms and delay that (and "paste to the previous window" style actions). The top bar
// therefore asks `hide_search_panel` with reason `activation` there, and with no reason (a dismissal) for the toggle.
// Mocked IPC only; the native immediate path itself is pinned by surface_hide/glue_tests.rs.
import { fireEvent, render, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import actionFixture from '../fixtures/search-actions.json';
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
const A = actionFixture.actions;
const calculatorRow: Row = {
  id: 'calculator:result', providerId: 'calculator', kind: 'calculator', title: '42', subtitle: '0x2A - 0b101010',
  action: A.copyText, terms: [], aliases: [], score: 9000, matchReason: 'calculator', recordKey: 'calculator:result'
};
const webRow: Row = {
  id: 'web:open-url', providerId: 'web', kind: 'web', title: 'Open https://github.com', subtitle: 'Open URL',
  action: A.openWebUrl, terms: [], aliases: [], score: 500, matchReason: 'url', recordKey: 'web:open-url'
};

let handlers: Map<string, Handler>;
let copyFails = false;
beforeEach(() => { handlers = new Map(); copyFails = false; });
afterEach(() => { vi.unstubAllGlobals(); });

async function openSearchWith(rows: Row[], query: string) {
  const tauri = tauriMocks();
  tauri.listen.mockImplementation(async (name: string, callback: Handler) => { handlers.set(name, callback); return vi.fn(); });
  tauri.invoke.mockImplementation(async (command: string, args?: { request?: { query?: string; sequence?: number } }) => {
    if (command === 'load_shell_settings') return { ui: { searchMode: 'centeredHotkey', lockTopBarHeight: true }, search: {}, quickCommands: { entries: [], history: [] } };
    if (command === 'search_engine') {
      return { query: args?.request?.query ?? '', sequence: args?.request?.sequence ?? 0, results: rows, providerTimings: [], health: [], generatedAt: '2026-11-23T10:00:00.000Z' };
    }
    if (command === 'copy_search_text' && copyFails) throw new Error('clipboard busy');
    return [];
  });
  const view = render(TopBar);
  const button = await view.findByRole('button', { name: 'Open search' });
  await fireEvent.click(button);
  await waitFor(() => expect(handlers.has('search-panel:activate')).toBe(true));
  handlers.get('search-panel:query')!({ payload: { query, inputSequence: 1 } });
  await waitFor(() => {
    const published = tauri.invoke.mock.calls.filter(([name]) => name === 'publish_search_panel').map(([, args]) => args?.payload);
    expect(published.some((payload) => payload?.results?.length === rows.length)).toBe(true);
  });
  return { button, tauri, activate: (payload: unknown) => handlers.get('search-panel:activate')!({ payload }) };
}
const hides = () => tauriMocks().invoke.mock.calls.filter(([name]) => name === 'hide_search_panel').map(([, args]) => args);

it.each([
  ['calculator copy', calculatorRow, 'calculator:result', '6*7'],
  ['web open', webRow, 'web:open-url', 'github.com']
])('activating a %s row hides the panel immediately (reason activation)', async (_name, row, id, query) => {
  const { activate } = await openSearchWith([row], query);
  activate({ id });
  await waitFor(() => expect(hides().length).toBeGreaterThan(0));
  expect(hides().every((args) => (args as { reason?: string } | undefined)?.reason === 'activation')).toBe(true);
});

it('a failed activation keeps the panel open: no hide at all, so nothing was dismissed early', async () => {
  copyFails = true;
  const { tauri, activate } = await openSearchWith([calculatorRow], '6*7');
  const before = hides().length;
  activate({ id: 'calculator:result' });
  await waitFor(() => expect(tauri.invoke.mock.calls.some(([name]) => name === 'copy_search_text')).toBe(true));
  await new Promise((resolve) => setTimeout(resolve, 60));
  expect(hides()).toHaveLength(before);
});

it('toggling the open search control closes with a dismissal (no activation reason)', async () => {
  const { button } = await openSearchWith([calculatorRow], '6*7');
  await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('true'));
  const before = hides().length;
  await fireEvent.click(button);
  await waitFor(() => expect(hides().length).toBeGreaterThan(before));
  const added = hides().slice(before);
  expect(added.some((args) => (args as { reason?: string } | undefined)?.reason === 'activation')).toBe(false);
});
