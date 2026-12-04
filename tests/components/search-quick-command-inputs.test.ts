// Quick Commands declared inputs, Phase 2: search Enter on a command whose required inputs are unsatisfied
// reveals it in the panel with `focusInputs: true`. Behaviour through the top-bar webview with mocked IPC; no
// native shell. Every other reveal keeps today's request (no `focusInputs`).
import { fireEvent, render, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import actionFixture from '../fixtures/search-actions.json';
import { createShellFeed } from '../support/settingsFeed';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/window', async () => {
  const { tauriMocks } = await import('./setup');
  return { getCurrentWindow: () => ({
    label: 'top-bar',
    listen: tauriMocks().listen,
    onDragDropEvent: vi.fn().mockResolvedValue(vi.fn())
  }) };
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
const quickRow: Row = {
  id: 'quick:release', providerId: 'commands', kind: 'command', title: 'Publish release', subtitle: 'Quick command',
  action: actionFixture.actions.runCommandQuick, terms: [], aliases: [], score: 800, matchReason: 'prefix', recordKey: 'quick:release'
};

let handlers: Map<string, Handler>;
let quickRunImpl: () => Promise<unknown>;

beforeEach(() => {
  handlers = new Map();
  quickRunImpl = async () => ({ outcome: 'started', runId: 'run-1', processId: 1 });
});
afterEach(() => { vi.unstubAllGlobals(); });

async function openSearch() {
  const tauri = tauriMocks();
  tauri.listen.mockImplementation(async (name: string, callback: Handler) => { handlers.set(name, callback); return vi.fn(); });
  const feed = createShellFeed({ settings: { ui: { searchMode: 'centeredHotkey', lockTopBarHeight: true }, search: {}, quickCommands: { entries: [], history: [] } } });
  tauri.invoke.mockImplementation(feed.wrap(async (command: string, args?: { request?: { query?: string; sequence?: number } }) => {
    if (command === 'search_engine') {
      return { query: args?.request?.query ?? '', sequence: args?.request?.sequence ?? 0, results: [quickRow],
        providerTimings: [], health: [], generatedAt };
    }
    if (command === 'run_search_quick_command') return quickRunImpl();
    return [];
  }, 'top-bar') as never);
  const view = render(TopBar);
  await fireEvent.click(await view.findByRole('button', { name: 'Open search' }));
  await waitFor(() => expect(handlers.has('search-panel:query')).toBe(true));
  await waitFor(() => expect(handlers.has('search-panel:activate')).toBe(true));
  handlers.get('search-panel:query')!({ payload: { query: 'publish', inputSequence: 1 } });
  await waitFor(() => {
    const published = tauri.invoke.mock.calls.filter(([name]) => name === 'publish_search_panel').map(([, args]) => args?.payload);
    expect(published.some((payload) => payload?.results?.length === 1)).toBe(true);
  });
  return { tauri, activate: (payload: unknown) => handlers.get('search-panel:activate')!({ payload }) };
}

const calls = (tauri: ReturnType<typeof tauriMocks>, command: string) => tauri.invoke.mock.calls.filter(([name]) => name === command);
const shownRequest = (tauri: ReturnType<typeof tauriMocks>) => (calls(tauri, 'show_command_panel')[0][1] as { request: Record<string, unknown> }).request;

it('an openPanel outcome for declared inputs reveals the command and asks the panel to focus the inputs form', async () => {
  quickRunImpl = async () => ({ outcome: 'openPanel', commandId: 'release', reason: 'declaredInputs' });
  const { tauri, activate } = await openSearch();
  activate({ id: 'quick:release', recordKey: 'quick:release', resultIndex: 0 });
  await waitFor(() => expect(calls(tauri, 'show_command_panel')).toHaveLength(1));
  expect(shownRequest(tauri)).toMatchObject({ commandId: 'release', focusInputs: true });
  expect(calls(tauri, 'run_quick_command')).toHaveLength(0);
});

it.each([
  ['a runtime-input outcome', { outcome: 'openPanel', commandId: 'release', reason: 'runtimeInput' }],
  ['an outcome from an older backend without a reason', { outcome: 'openPanel', commandId: 'release' }]
])('%s reveals the command without focusing the inputs form', async (_name, outcome) => {
  quickRunImpl = async () => outcome;
  const { tauri, activate } = await openSearch();
  activate({ id: 'quick:release', recordKey: 'quick:release', resultIndex: 0 });
  await waitFor(() => expect(calls(tauri, 'show_command_panel')).toHaveLength(1));
  expect(shownRequest(tauri).commandId).toBe('release');
  expect(shownRequest(tauri).focusInputs ?? false).toBe(false);
});

it('the reveal intent (Shift+Enter) never runs the command and never asks to focus the inputs form', async () => {
  const { tauri, activate } = await openSearch();
  activate({ id: 'quick:release', recordKey: 'quick:release', resultIndex: 0, intent: 'reveal' });
  await waitFor(() => expect(calls(tauri, 'show_command_panel')).toHaveLength(1));
  expect(calls(tauri, 'run_search_quick_command')).toHaveLength(0);
  expect(shownRequest(tauri).focusInputs ?? false).toBe(false);
});

it('a started outcome opens no panel at all', async () => {
  const { tauri, activate } = await openSearch();
  activate({ id: 'quick:release', recordKey: 'quick:release', resultIndex: 0 });
  await waitFor(() => expect(calls(tauri, 'hide_search_panel').length).toBeGreaterThan(0));
  expect(calls(tauri, 'show_command_panel')).toHaveLength(0);
});
