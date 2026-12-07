// FE-01 (search speed audit 2026-12-06): stale-while-revalidate for the top-bar search session.
// Production TopBar + SearchController behind mocked IPC; `search_engine` is held open per query so the stale window
// (new query typed, first non-typing payload not yet arrived) can be observed and probed. No native shell.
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
type Payload = { query: string; results: Array<{ id: string; recordKey?: string }>; phase?: string; selectedIndex: number; sequence?: number; statusMessage: string };

const fileRow = (name: string, score = 100): Row => ({
  id: `file:${name}`, providerId: 'everything', kind: 'file', title: name, subtitle: `C:\\data\\${name}`, path: `C:\\data\\${name}`,
  action: actionFixture.actions.openFile, terms: [], aliases: [], score, matchReason: 'prefix', recordKey: `rk:${name}`
});
const OLD = [fileRow('note.txt', 300), fileRow('notes.md', 200), fileRow('node.js', 100)];
const NEW = [fileRow('notebook.pdf', 400), fileRow('note.txt', 300)];

let handlers: Map<string, Handler>;
let engineRequests: Map<string, { sequence: number; resolve: (rows: Row[]) => void; reject: (error: Error) => void }>;
let inputSequence: number;
let supersededQueries: Set<string>;

beforeEach(() => { handlers = new Map(); engineRequests = new Map(); supersededQueries = new Set(); inputSequence = 0; });
afterEach(() => { vi.unstubAllGlobals(); });

const published = (tauri: ReturnType<typeof tauriMocks>): Payload[] =>
  tauri.invoke.mock.calls.filter(([name]) => name === 'publish_search_panel').map(([, args]) => args?.payload as Payload);
const calls = (tauri: ReturnType<typeof tauriMocks>, command: string) => tauri.invoke.mock.calls.filter(([name]) => name === command);
const ids = (payload: Payload | undefined) => payload?.results.map((row) => row.id);

async function openSearch() {
  const tauri = tauriMocks();
  tauri.listen.mockImplementation(async (name: string, callback: Handler) => { handlers.set(name, callback); return vi.fn(); });
  const feed = createShellFeed({ settings: { ui: { searchMode: 'centeredHotkey', lockTopBarHeight: true }, search: {}, quickCommands: { entries: [], history: [] } } });
  tauri.invoke.mockImplementation(feed.wrap(async (command: string, args?: { request?: { query?: string; sequence?: number } }) => {
    if (command === 'search_engine') {
      const { query = '', sequence = 0 } = args?.request ?? {};
      const rows = await new Promise<Row[]>((resolve, reject) => { engineRequests.set(query, { sequence, resolve, reject }); });
      return { query, sequence, results: rows, providerTimings: [], health: [], generatedAt: '2026-11-23T10:00:00.000Z', ...(supersededQueries.has(query) ? { superseded: true } : {}) };
    }
    return [];
  }, 'top-bar') as never);
  const view = render(TopBar);
  await fireEvent.click(await view.findByRole('button', { name: 'Open search' }));
  await waitFor(() => expect(handlers.has('search-panel:query')).toBe(true));
  await waitFor(() => expect(handlers.has('search-panel:activate')).toBe(true));
  const type = (query: string) => handlers.get('search-panel:query')!({ payload: { query, inputSequence: (inputSequence += 1) } });
  const answer = async (query: string, rows: Row[]) => {
    await waitFor(() => expect(engineRequests.has(query)).toBe(true));
    engineRequests.get(query)!.resolve(rows);
  };
  // Settle "no" with OLD rows so they are the visible result set.
  type('no');
  await answer('no', OLD);
  await waitFor(() => expect(ids(published(tauri).findLast((p) => p.query === 'no' && p.phase === 'complete'))).toEqual(OLD.map((r) => r.id)));
  const fail = async (query: string) => {
    await waitFor(() => expect(engineRequests.has(query)).toBe(true));
    engineRequests.get(query)!.reject(new Error('engine down'));
  };
  const progress = (query: string, phase: string, results: Row[], statusMessage = 'Showing search results') =>
    handlers.get('search-engine:progress')!({ payload: { query, sequence: engineRequests.get(query)!.sequence, phase, results, statusMessage, generatedAt: '2026-11-23T10:00:00.000Z' } });
  const supersede = async (query: string) => { supersededQueries.add(query); await answer(query, []); };
  return { tauri, type, answer, fail, progress, supersede };
}

it('typing a new query keeps the previous rows in every payload published while the new search is pending', async () => {
  const { tauri, type } = await openSearch();
  const before = published(tauri).length;
  type('not');
  await waitFor(() => expect(published(tauri).slice(before).some((p) => p.query === 'not')).toBe(true));
  const duringStale = published(tauri).slice(before);
  expect(duringStale.length).toBeGreaterThan(0);
  for (const payload of duringStale) {
    expect(ids(payload), `payload for "${payload.query}" (${payload.phase}) blanked the list`).toEqual(OLD.map((r) => r.id));
  }
  const typing = duringStale.find((p) => p.query === 'not');
  expect(typing?.phase).toBe('typing');
  expect(typing?.selectedIndex).toBeGreaterThanOrEqual(0);
  expect(typing!.selectedIndex).toBeLessThan(OLD.length);
});

it('the first non-typing payload of the new query replaces the stale rows and keeps selection in range', async () => {
  const { tauri, type, answer } = await openSearch();
  type('not');
  await waitFor(() => expect(published(tauri).some((p) => p.query === 'not')).toBe(true));
  await answer('not', NEW);
  await waitFor(() => expect(ids(published(tauri).findLast((p) => p.query === 'not' && p.phase === 'complete'))).toEqual(NEW.map((r) => r.id)));
  const done = published(tauri).findLast((p) => p.query === 'not' && p.phase === 'complete')!;
  expect(done.selectedIndex).toBeGreaterThanOrEqual(0);
  expect(done.selectedIndex).toBeLessThan(NEW.length);
});

it('clearing the query empties the list at once instead of keeping stale rows', async () => {
  const { tauri, type } = await openSearch();
  type('');
  await waitFor(() => expect(published(tauri).some((p) => p.query === '' && p.results.length === 0 && p.sequence !== undefined && p.statusMessage === 'Search is ready')).toBe(true));
});

it('stale rows cannot be activated as if they belonged to the new query (activate relay and Enter)', async () => {
  const { tauri, type } = await openSearch();
  type('not');
  await waitFor(() => expect(published(tauri).some((p) => p.query === 'not')).toBe(true));
  const hidesBefore = calls(tauri, 'hide_search_panel').length;
  handlers.get('search-panel:activate')!({ payload: { id: 'file:notes.md', recordKey: 'rk:notes.md', resultIndex: 1 } });
  handlers.get('search-panel:key')!({ payload: 'Enter' });
  await new Promise((resolve) => setTimeout(resolve, 150));
  for (const unrelated of ['open_shell_path', 'launch_app_path', 'run_search_action']) {
    expect(calls(tauri, unrelated), `${unrelated} ran for a row of the previous query`).toHaveLength(0);
  }
  expect(calls(tauri, 'hide_search_panel')).toHaveLength(hidesBefore);
});

it('once the new rows arrive, activating one of them works (the stale guard does not stay on)', async () => {
  const { tauri, type, answer } = await openSearch();
  type('not');
  await answer('not', NEW);
  await waitFor(() => expect(ids(published(tauri).findLast((p) => p.query === 'not' && p.phase === 'complete'))).toEqual(NEW.map((r) => r.id)));
  handlers.get('search-panel:activate')!({ payload: { id: 'file:notebook.pdf', recordKey: 'rk:notebook.pdf', resultIndex: 0 } });
  await waitFor(() => expect(calls(tauri, 'open_shell_path')).toHaveLength(1));
  expect(calls(tauri, 'open_shell_path')[0][1]).toEqual({ path: 'C:\\data\\notebook.pdf' });
});

const settled = () => new Promise((resolve) => setTimeout(resolve, 150));

it('pin-folder during the stale window pins nothing; after the new rows arrive it pins', async () => {
  const { tauri, type, answer } = await openSearch();
  type('not');
  await waitFor(() => expect(published(tauri).some((p) => p.query === 'not')).toBe(true));
  await waitFor(() => expect(handlers.has('search-panel:pin-folder')).toBe(true));
  handlers.get('search-panel:pin-folder')!({ payload: 'C:\\data\\old-folder' });
  await settled();
  expect(calls(tauri, 'pin_stack_folder'), 'a folder of the previous query was pinned').toHaveLength(0);
  await answer('not', NEW);
  await waitFor(() => expect(ids(published(tauri).findLast((p) => p.query === 'not' && p.phase === 'complete'))).toEqual(NEW.map((r) => r.id)));
  handlers.get('search-panel:pin-folder')!({ payload: 'C:\\data\\new-folder' });
  await waitFor(() => expect(calls(tauri, 'pin_stack_folder')).toHaveLength(1));
  expect(calls(tauri, 'pin_stack_folder')[0][1]).toEqual({ path: 'C:\\data\\new-folder' });
});

it('a Ctrl+K action request during the stale window is refused and runs nothing', async () => {
  const { tauri, type } = await openSearch();
  type('not');
  await waitFor(() => expect(published(tauri).some((p) => p.query === 'not')).toBe(true));
  handlers.get('search-panel:action')!({ payload: { requestId: 'req-stale', resultId: 'file:notes.md', recordKey: 'rk:notes.md', sequence: 1, actionId: 'open' } });
  await waitFor(() => expect(tauri.emitTo.mock.calls.some(([, event, payload]) => event === 'search-panel:action-result' && payload?.requestId === 'req-stale')).toBe(true));
  const reply = tauri.emitTo.mock.calls.find(([, event, payload]) => event === 'search-panel:action-result' && payload?.requestId === 'req-stale')![2];
  expect(reply.response.outcome).toBe('refused');
  expect(calls(tauri, 'run_search_result_action')).toHaveLength(0);
  expect(calls(tauri, 'open_shell_path')).toHaveLength(0);
});

it('a failing search clears the stale rows and shows the error (rejected search_engine)', async () => {
  const { tauri, type, fail } = await openSearch();
  vi.spyOn(console, 'error').mockImplementation(() => undefined);
  type('not');
  await waitFor(() => expect(published(tauri).some((p) => p.query === 'not')).toBe(true));
  await fail('not');
  await waitFor(() => expect(published(tauri).some((p) => p.query === 'not' && p.phase === 'error')).toBe(true));
  const error = published(tauri).findLast((p) => p.query === 'not' && p.phase === 'error')!;
  expect(ids(error), 'stale rows of the previous query left under an error').toEqual([]);
  expect(error.statusMessage).toBe('Search unavailable');
});

it('an error progress payload with no rows clears the stale rows too', async () => {
  const { tauri, type, progress } = await openSearch();
  type('not');
  await waitFor(() => expect(handlers.has('search-engine:progress')).toBe(true));
  await waitFor(() => expect(engineRequests.has('not')).toBe(true));
  progress('not', 'error', [], 'Search failed');
  await waitFor(() => expect(published(tauri).some((p) => p.query === 'not' && p.phase === 'error')).toBe(true));
  const error = published(tauri).findLast((p) => p.query === 'not' && p.phase === 'error')!;
  expect(ids(error), 'stale rows of the previous query left under an error').toEqual([]);
  expect(error.statusMessage).toBe('Search failed');
});

it('a selection made on stale rows is not carried onto the same row of the new query as an explicit choice', async () => {
  const { tauri, type, progress } = await openSearch();
  type('not');
  await waitFor(() => expect(published(tauri).some((p) => p.query === 'not')).toBe(true));
  await waitFor(() => expect(handlers.has('search-engine:progress')).toBe(true));
  handlers.get('search-panel:key')!({ payload: 'ArrowDown' }); // stale selection: notes.md (index 1)
  handlers.get('search-panel:select')!({ payload: { id: 'file:notes.md', recordKey: 'rk:notes.md', resultIndex: 1 } });
  await settled();
  await waitFor(() => expect(engineRequests.has('not')).toBe(true));
  // New rows: notes.md now sits at index 2; with a carried-over choice the selection would follow it there.
  progress('not', 'local', [fileRow('notebook.pdf', 400), fileRow('note.txt', 300), fileRow('notes.md', 200)]);
  await waitFor(() => expect(published(tauri).some((p) => p.query === 'not' && p.phase === 'local')).toBe(true));
  const interim = published(tauri).findLast((p) => p.query === 'not' && p.phase === 'local')!;
  expect(interim.results[interim.selectedIndex]?.id, 'selection followed a stale choice').not.toBe('file:notes.md');
});

// Rust's latest sequence only moves up; after a webview reload the counter restarts, so Rust answers "superseded".
// ASSUMED CONTRACT (fixer to confirm): the response carries `superseded: true`. The frontend must ignore it and keep waiting.
it('a superseded engine response is not applied as a final empty result; the stale rows stay and later payloads still apply', async () => {
  const { tauri, type, supersede, progress } = await openSearch();
  type('not');
  await waitFor(() => expect(published(tauri).some((p) => p.query === 'not')).toBe(true));
  const before = published(tauri).length;
  await supersede('not');
  await settled();
  const after = published(tauri).slice(before).filter((p) => p.query === 'not');
  expect(after.filter((p) => p.phase === 'complete'), 'published an empty Complete for a superseded answer').toEqual([]);
  expect(published(tauri).findLast((p) => p.query === 'not')?.results.length).toBeGreaterThan(0);
  // Still waiting: a streamed payload for the same search is applied.
  progress('not', 'local', NEW);
  await waitFor(() => expect(ids(published(tauri).findLast((p) => p.query === 'not' && p.phase === 'local'))).toEqual(NEW.map((r) => r.id)));
});
