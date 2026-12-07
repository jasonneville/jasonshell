// Tier 3 item 3 hardening (component, mocked IPC): the top bar keeps a search's sequence and phase when it republishes after a
// selection (result actions are bound to that sequence), and an interim payload that lacks the chosen row can neither run nor count.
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
const A = actionFixture.actions;
const generatedAt = '2026-11-23T10:00:00.000Z';

function row(id: string, kind: string, providerId: string, matchReason: string, action: unknown, recordKey = id): Row {
  return { id, providerId, kind, title: id, terms: [], aliases: [], score: 100, matchReason, recordKey, action };
}
const file = row('everything:a', 'file', 'everything', 'prefix', A.openFile);
const file2 = row('everything:b', 'file', 'everything', 'prefix', A.openFile);
const weakQuick = row('quick:w', 'command', 'commands', 'wordPrefix', A.runCommandQuick);

let handlers: Map<string, Handler>;
let pending: Array<{ request: { query: string; sequence: number }; resolve: (rows: Row[]) => void }>;
let holdNext: boolean;
let initialRows: Row[];

beforeEach(() => { handlers = new Map(); pending = []; holdNext = false; initialRows = []; });
afterEach(() => { vi.unstubAllGlobals(); });

function response(request: { query: string; sequence: number }, results: Row[]) {
  return { query: request.query, sequence: request.sequence, results, providerTimings: [], health: [], generatedAt };
}

async function mountSearch(rows: Row[], query: string) {
  initialRows = rows;
  const tauri = tauriMocks();
  tauri.listen.mockImplementation(async (name: string, callback: Handler) => { handlers.set(name, callback); return vi.fn(); });
  // Rust owns the settings the bar follows: the bar starts from the state feed (window `top-bar`).
  const feed = createShellFeed({ settings: { ui: { searchMode: 'centeredHotkey', lockTopBarHeight: true }, search: {}, quickCommands: { entries: [], history: [] } } });
  tauri.invoke.mockImplementation(feed.wrap(async (command: string, args?: { request?: { query: string; sequence: number } }) => {
    if (command === 'search_engine') {
      const request = args!.request!;
      if (holdNext) {
        holdNext = false;
        return new Promise((resolve) => pending.push({ request, resolve: (results) => resolve(response(request, results)) }));
      }
      return response(request, initialRows);
    }
    return [];
  }, 'top-bar') as never);
  const view = render(TopBar);
  await fireEvent.click(await view.findByRole('button', { name: 'Open search' }));
  await waitFor(() => expect(handlers.has('search-panel:query')).toBe(true));
  handlers.get('search-panel:query')!({ payload: { query, inputSequence: 1 } });
  await waitFor(() => expect(lastPayload(tauri)?.results?.length).toBe(rows.length));
  return { view, tauri };
}

type Published = { query: string; selectedIndex: number; results: Array<{ id: string }>; phase?: string; sequence?: number };
function lastPayload(tauri: ReturnType<typeof tauriMocks>) {
  // Selection-only moves are `publish_search_panel_selection` events: the effective selection is the latest of a payload or such an event.
  const calls = tauri.invoke.mock.calls;
  const lastFull = calls.map(([name]) => name).lastIndexOf('publish_search_panel');
  const payload = calls[lastFull]?.[1]?.payload as Published | undefined;
  const later = calls.slice(lastFull + 1).filter(([name]) => name === 'publish_search_panel_selection').at(-1)?.[1]?.selection as { sequence: number; index: number } | undefined;
  return payload && later ? { ...payload, selectedIndex: later.index, sequence: later.sequence } : payload;
}

function select(target: Row, resultIndex: number) {
  handlers.get('search-panel:select')!({ payload: { id: target.id, recordKey: target.recordKey, resultIndex } });
}

async function startRetry(generation: number) {
  holdNext = true;
  handlers.get('search-index:refreshed')!({ payload: { providerId: 'apps', entryCount: 5, generatedAtEpochSecs: generation } });
  await waitFor(() => expect(pending.length).toBeGreaterThan(0));
  return pending.shift()!;
}

function interim(request: { query: string; sequence: number }, results: Row[]) {
  handlers.get('search-engine:progress')!({ payload: {
    query: request.query, sequence: request.sequence, phase: 'local', results,
    providerTimings: [], statusMessage: 'local results', generatedAt
  } });
}

const enterKey = () => handlers.get('search-panel:key')!({ payload: 'Enter' });
const commandsSeen = (tauri: ReturnType<typeof tauriMocks>, names: string[]) =>
  tauri.invoke.mock.calls.filter(([name]) => names.includes(String(name)));
const sideEffects = (tauri: ReturnType<typeof tauriMocks>) =>
  commandsSeen(tauri, ['open_search_url', 'run_search_quick_command', 'copy_search_text', 'open_shell_path', 'launch_app_path']);

it('a selection republish keeps the search sequence and phase that result actions are bound to', async () => {
  const { tauri } = await mountSearch([file, file2], 'foo');
  const sequence = lastPayload(tauri)?.sequence;
  expect(typeof sequence).toBe('number');
  expect(lastPayload(tauri)?.phase).toBe('complete');
  select(file2, 1);
  await waitFor(() => expect(lastPayload(tauri)?.selectedIndex).toBe(1));
  expect(lastPayload(tauri)?.sequence).toBe(sequence);
  expect(lastPayload(tauri)?.phase).toBe('complete');
  select(file, 0);
  await waitFor(() => expect(lastPayload(tauri)?.selectedIndex).toBe(0));
  expect(lastPayload(tauri)?.sequence).toBe(sequence);
});

it('a selection made during an interim phase keeps that phase and sequence so the final payload still applies', async () => {
  const { tauri } = await mountSearch([file, file2], 'foo');
  const retry = await startRetry(400);
  interim(retry.request, [file, file2]);
  await waitFor(() => expect(lastPayload(tauri)?.phase).toBe('local'));
  const sequence = lastPayload(tauri)?.sequence;
  select(file2, 1);
  await waitFor(() => expect(lastPayload(tauri)?.selectedIndex).toBe(1));
  expect(lastPayload(tauri)?.phase, 'a republish must not upgrade an interim search to complete').toBe('local');
  expect(lastPayload(tauri)?.sequence).toBe(sequence);
  retry.resolve([file, file2]);
  await waitFor(() => expect(lastPayload(tauri)?.phase).toBe('complete'));
  expect(lastPayload(tauri)?.sequence).toBe(sequence);
});

it('repeated selection republishes never move the sequence', async () => {
  const { tauri } = await mountSearch([file, file2], 'foo');
  const seen = new Set<number | undefined>();
  for (let step = 0; step < 4; step += 1) {
    const index = step % 2 ? 0 : 1;
    select(index ? file2 : file, index);
    await waitFor(() => expect(lastPayload(tauri)?.selectedIndex).toBe(index));
    seen.add(lastPayload(tauri)?.sequence);
  }
  expect(seen.size).toBe(1);
});

it('an interim payload that lacks the chosen row runs nothing and counts no activation', async () => {
  const { tauri } = await mountSearch([file, weakQuick], 'foo');
  select(weakQuick, 1);
  await waitFor(() => expect(lastPayload(tauri)?.selectedIndex).toBe(1));
  const retry = await startRetry(500);
  interim(retry.request, [file, file2]);
  await waitFor(() => expect(lastPayload(tauri)?.selectedIndex).toBe(-1));
  enterKey();
  await new Promise((resolve) => setTimeout(resolve, 100));
  expect(sideEffects(tauri)).toHaveLength(0);
  expect(commandsSeen(tauri, ['run_search_result_action', 'note_search_activation'])).toHaveLength(0);
  retry.resolve([file, file2, weakQuick]);
  await waitFor(() => expect(lastPayload(tauri)?.selectedIndex).toBe(2));
});
