// Search audit FE-09 (Lane D): relay/publish failures are not swallowed. Contract: a failed relay shows an error status in the
// panel ("Search unavailable" text in the role=status region) and the LATEST relay is retried exactly once (a stale, superseded
// relay is never replayed). A failed publish (top bar -> panel) retries the latest payload exactly once.
import { fireEvent, render, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import SearchPanelSurface from '../../src/components/SearchPanelSurface.svelte';
import TopBar from '../../src/components/TopBar.svelte';
import { createSearchPanelEmitter } from '../../src/features/search/searchPanelEmits';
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
const queryRelays = (tauri: ReturnType<typeof tauriMocks>) =>
  tauri.emitTo.mock.calls.filter((args) => args[1] === 'search-panel:query').map((args) => (args[2] as { query: string }).query);

/** Rejects only the first `search-panel:query` relay (other relay kinds, e.g. interaction, always succeed). */
function failQueryRelayOnce(tauri: ReturnType<typeof tauriMocks>) {
  let failed = false;
  tauri.emitTo.mockImplementation(async (_target: string, event: string) => {
    if (event === 'search-panel:query' && !failed) { failed = true; throw new Error('blip'); }
  });
}

beforeEach(() => {
  HTMLElement.prototype.scrollIntoView = vi.fn();
  if (typeof HTMLElement.prototype.showPopover !== 'function') {
    for (const [name, display, state] of [['showPopover', 'block', 'open'], ['hidePopover', 'none', 'closed']] as const) {
      Object.defineProperty(HTMLElement.prototype, name, { configurable: true, value(this: HTMLElement) {
        this.style.display = display;
        this.dispatchEvent(Object.assign(new Event('toggle'), { newState: state }));
      } });
    }
  }
});
afterEach(() => { vi.useRealTimers(); });

// ---- panel -> top bar relays ---------------------------------------------------------------------------------------

it('FE-09: a failed query relay is retried exactly once, then reported', async () => {
  const tauri = tauriMocks();
  tauri.invoke.mockResolvedValue(null);
  tauri.emitTo.mockRejectedValue(new Error('relay down'));
  const onError = vi.fn();
  createSearchPanelEmitter(onError).query({ query: 'a', inputSequence: 1 });
  await vi.waitFor(() => expect(onError).toHaveBeenCalled(), { timeout: 5_000 });
  await new Promise((resolve) => setTimeout(resolve, 600));
  expect(queryRelays(tauri), 'original + exactly one retry').toEqual(['a', 'a']);
});

it('FE-09: a retry that succeeds delivers the latest relay once and leaves no error', async () => {
  const tauri = tauriMocks();
  tauri.invoke.mockResolvedValue(null);
  failQueryRelayOnce(tauri);
  const onError = vi.fn();
  createSearchPanelEmitter(onError).query({ query: 'a', inputSequence: 1 });
  await vi.waitFor(() => expect(queryRelays(tauri)).toEqual(['a', 'a']), { timeout: 5_000 });
  await new Promise((resolve) => setTimeout(resolve, 600));
  expect(queryRelays(tauri)).toEqual(['a', 'a']);
  expect(onError, 'a recovered relay is not an error').not.toHaveBeenCalled();
});

it('FE-09: only the LATEST relay is retried - a failed relay that was superseded is not replayed', async () => {
  const tauri = tauriMocks();
  tauri.invoke.mockResolvedValue(null);
  tauri.emitTo.mockRejectedValue(new Error('relay down'));
  const emitter = createSearchPanelEmitter(vi.fn());
  emitter.query({ query: 'a', inputSequence: 1 });
  emitter.query({ query: 'ab', inputSequence: 2 });
  await vi.waitFor(() => expect(queryRelays(tauri).filter((q) => q === 'ab').length).toBeGreaterThanOrEqual(2), { timeout: 5_000 });
  await new Promise((resolve) => setTimeout(resolve, 600));
  expect(queryRelays(tauri)).toEqual(['a', 'ab', 'ab']);
});

it('FE-09: when the latest relay succeeds, a failed older relay is not retried', async () => {
  const tauri = tauriMocks();
  tauri.invoke.mockResolvedValue(null);
  failQueryRelayOnce(tauri);
  const emitter = createSearchPanelEmitter(vi.fn());
  emitter.query({ query: 'a', inputSequence: 1 });
  emitter.query({ query: 'ab', inputSequence: 2 });
  await new Promise((resolve) => setTimeout(resolve, 800));
  expect(queryRelays(tauri).filter((q) => q === 'a'), 'the superseded relay is never replayed').toHaveLength(1);
});

it('FE-09: a persistent relay failure shows an error status in the panel; a later live update clears it', async () => {
  const tauri = tauriMocks();
  const handlers = new Map<string, Handler>();
  tauri.listen.mockImplementation(async (name: string, callback: Handler) => { handlers.set(name, callback); return vi.fn(); });
  tauri.invoke.mockResolvedValue(null);
  tauri.emitTo.mockRejectedValue(new Error('relay down'));
  const view = render(SearchPanelSurface);
  await waitFor(() => expect(handlers.has('search-panel:update')).toBe(true));
  const input = view.getByRole('combobox', { name: 'Search Everything' }) as HTMLInputElement;
  await fireEvent.input(input, { target: { value: 'git' } });
  const status = () => view.getByRole('status').textContent ?? '';
  await waitFor(() => expect(status()).toMatch(/search unavailable/i), { timeout: 5_000 });
  expect(queryRelays(tauri), 'original + one retry, no loop').toEqual(['git', 'git']);
  handlers.get('search-panel:update')!({ payload: { query: 'git', results: [], selectedIndex: -1, statusMessage: 'No search results matched', presentation: 'centered', phase: 'complete', sequence: 5 } });
  await waitFor(() => expect(status()).not.toMatch(/search unavailable/i));
  view.unmount();
});

it('FE-09: a relay that recovers on the retry never shows the error status', async () => {
  const tauri = tauriMocks();
  tauri.listen.mockResolvedValue(vi.fn());
  tauri.invoke.mockResolvedValue(null);
  failQueryRelayOnce(tauri);
  const view = render(SearchPanelSurface);
  const input = view.getByRole('combobox', { name: 'Search Everything' }) as HTMLInputElement;
  await fireEvent.input(input, { target: { value: 'git' } });
  await waitFor(() => expect(queryRelays(tauri)).toEqual(['git', 'git']), { timeout: 5_000 });
  await new Promise((resolve) => setTimeout(resolve, 600));
  expect(view.getByRole('status').textContent ?? '').not.toMatch(/search unavailable/i);
  view.unmount();
});

// ---- top bar -> panel publish --------------------------------------------------------------------------------------

type Published = { query: string; phase?: string };
async function openTopBarSearch(failQuery: string, failures: number) {
  const tauri = tauriMocks();
  const handlers = new Map<string, Handler>();
  let failed = 0;
  tauri.listen.mockImplementation(async (name: string, callback: Handler) => { handlers.set(name, callback); return vi.fn(); });
  const feed = createShellFeed({ settings: { ui: { searchMode: 'centeredHotkey', lockTopBarHeight: true }, search: {}, quickCommands: { entries: [], history: [] } } });
  tauri.invoke.mockImplementation(feed.wrap(async (command: string, args?: { payload?: Published }) => {
    if (command === 'search_engine') return new Promise(() => undefined);
    if (command === 'publish_search_panel' && args?.payload?.query === failQuery && failed < failures) {
      failed += 1;
      throw new Error('publish down');
    }
    return [];
  }, 'top-bar') as never);
  const view = render(TopBar);
  await fireEvent.click(await view.findByRole('button', { name: 'Open search' }));
  await waitFor(() => expect(handlers.has('search-panel:query')).toBe(true));
  const publishes = (query: string) => tauri.invoke.mock.calls.filter(([name, args]) => name === 'publish_search_panel' && (args?.payload as Published | undefined)?.query === query && (args?.payload as Published).phase === 'typing');
  return { handlers, publishes, type: (query: string) => handlers.get('search-panel:query')!({ payload: { query, inputSequence: 1 } }) };
}

it('FE-09: a failed publish of the latest payload is retried exactly once', async () => {
  const ctx = await openTopBarSearch('nope', 99);
  ctx.type('nope');
  await waitFor(() => expect(ctx.publishes('nope').length).toBeGreaterThanOrEqual(2), { timeout: 5_000 });
  await new Promise((resolve) => setTimeout(resolve, 800));
  expect(ctx.publishes('nope'), 'original + exactly one retry').toHaveLength(2);
});

it('FE-09: a publish that recovers on the retry is not retried again', async () => {
  const ctx = await openTopBarSearch('nope', 1);
  ctx.type('nope');
  await waitFor(() => expect(ctx.publishes('nope').length).toBeGreaterThanOrEqual(2), { timeout: 5_000 });
  await new Promise((resolve) => setTimeout(resolve, 800));
  expect(ctx.publishes('nope')).toHaveLength(2);
});

// ---- review round: lifecycle of retries (close/hide must cancel them) ----------------------------------------------

async function openWithFirstPublishFailing() {
  const tauri = tauriMocks();
  const handlers = new Map<string, Handler>();
  let publishCalls = 0;
  tauri.listen.mockImplementation(async (name: string, callback: Handler) => { handlers.set(name, callback); return vi.fn(); });
  const feed = createShellFeed({ settings: { ui: { searchMode: 'centeredHotkey', lockTopBarHeight: true }, search: {}, quickCommands: { entries: [], history: [] } } });
  tauri.invoke.mockImplementation(feed.wrap(async (command: string) => {
    if (command === 'search_engine') return new Promise(() => undefined);
    if (command === 'publish_search_panel') {
      publishCalls += 1;
      if (publishCalls === 1) throw new Error('publish down');
    }
    return [];
  }, 'top-bar') as never);
  const view = render(TopBar);
  await fireEvent.click(await view.findByRole('button', { name: 'Open search' }));
  await waitFor(() => expect(handlers.has('search-panel:key')).toBe(true));
  const count = (name: string) => tauri.invoke.mock.calls.filter(([command]) => command === name).length;
  return { tauri, handlers, view, count };
}

it('review 1: a failed publish is not retried after the panel closed, and the next open publishes (not deduped by a stale signature)', async () => {
  const ctx = await openWithFirstPublishFailing();
  expect(ctx.count('publish_search_panel')).toBe(1);
  ctx.handlers.get('search-panel:key')!({ payload: 'Escape' });
  await waitFor(() => expect(ctx.count('hide_search_panel')).toBe(1));
  const afterClose = ctx.count('publish_search_panel');
  await new Promise((resolve) => setTimeout(resolve, 500)); // > the 150 ms retry delay
  expect(ctx.count('publish_search_panel'), 'no publish retry once the search was closed').toBe(afterClose);
  await fireEvent.click(await ctx.view.findByRole('button', { name: 'Open search' }));
  await waitFor(() => expect(ctx.count('publish_search_panel')).toBeGreaterThan(afterClose));
  const reopened = ctx.tauri.invoke.mock.calls.filter(([command]) => command === 'publish_search_panel').at(-1)![1] as { payload: { presentation?: string } };
  expect(reopened.payload.presentation, 'the reopen published the open payload').toBe('centered');
});

it('review 2a: a query relay that failed is not retried once the panel is emptied by a live update', async () => {
  const tauri = tauriMocks();
  const handlers = new Map<string, Handler>();
  tauri.listen.mockImplementation(async (name: string, callback: Handler) => { handlers.set(name, callback); return vi.fn(); });
  tauri.invoke.mockResolvedValue(null);
  tauri.emitTo.mockRejectedValue(new Error('relay down'));
  const view = render(SearchPanelSurface);
  await waitFor(() => expect(handlers.has('search-panel:update')).toBe(true));
  await fireEvent.input(view.getByRole('combobox', { name: 'Search Everything' }), { target: { value: 'git' } });
  await waitFor(() => expect(queryRelays(tauri)).toEqual(['git']));
  handlers.get('search-panel:update')!({ payload: { query: '', results: [], selectedIndex: 0, statusMessage: 'Search is ready', sequence: 99 } });
  await new Promise((resolve) => setTimeout(resolve, 500));
  expect(queryRelays(tauri), 'the hide emptied the panel: the stale query must not be replayed').toEqual(['git']);
  view.unmount();
});

it('review 2b: a query relay that failed is not retried after Escape hides the panel', async () => {
  const tauri = tauriMocks();
  tauri.listen.mockResolvedValue(vi.fn());
  tauri.invoke.mockResolvedValue(null);
  tauri.emitTo.mockRejectedValue(new Error('relay down'));
  const view = render(SearchPanelSurface);
  const input = view.getByRole('combobox', { name: 'Search Everything' });
  await fireEvent.input(input, { target: { value: 'git' } });
  await waitFor(() => expect(queryRelays(tauri)).toEqual(['git']));
  await fireEvent.keyDown(input, { key: 'Escape' });
  await new Promise((resolve) => setTimeout(resolve, 500));
  expect(queryRelays(tauri)).toEqual(['git']);
  view.unmount();
});

// The top bar no longer guards `receivePanelQuery` on `open` (typing from the panel while closed opens search), so a stale relay is
// prevented at the source: the panel cancels its pending query retry when it hides or Escape is pressed.
it('review 2c: a failed first query relay is not replayed after Escape, so no late query reaches the top bar and no search starts', async () => {
  const tauri = tauriMocks();
  tauri.listen.mockResolvedValue(vi.fn());
  tauri.invoke.mockResolvedValue(null);
  failQueryRelayOnce(tauri);
  const view = render(SearchPanelSurface);
  const input = view.getByRole('combobox', { name: 'Search Everything' });
  await fireEvent.input(input, { target: { value: 'late' } });
  await waitFor(() => expect(queryRelays(tauri)).toEqual(['late']));
  await fireEvent.keyDown(input, { key: 'Escape' });
  await new Promise((resolve) => setTimeout(resolve, 500)); // well past the query retry delay
  expect(queryRelays(tauri), 'no second search-panel:query emit after Escape').toEqual(['late']);
  expect(tauri.invoke.mock.calls.filter(([command]) => command === 'search_engine'), 'no search starts').toHaveLength(0);
  view.unmount();
});

it('review 4: "Search unavailable" also clears when a later query relay succeeds, with no live update', async () => {
  const tauri = tauriMocks();
  tauri.listen.mockResolvedValue(vi.fn());
  tauri.invoke.mockResolvedValue(null);
  let down = true;
  tauri.emitTo.mockImplementation(async (_target: string, event: string) => {
    if (event === 'search-panel:query' && down) throw new Error('relay down');
  });
  const view = render(SearchPanelSurface);
  const input = view.getByRole('combobox', { name: 'Search Everything' });
  const status = () => view.getByRole('status').textContent ?? '';
  await fireEvent.input(input, { target: { value: 'git' } });
  await waitFor(() => expect(status()).toMatch(/search unavailable/i), { timeout: 5_000 });
  down = false;
  await fireEvent.input(input, { target: { value: 'gits' } });
  await waitFor(() => expect(status()).not.toMatch(/search unavailable/i), { timeout: 5_000 });
  view.unmount();
});

// ---- review round (SB-11): publish ordering and in-flight relay at hide ---------------------------------------------

async function openWithControlledPublish() {
  const tauri = tauriMocks();
  const handlers = new Map<string, Handler>();
  const started: Array<{ payload: { query: string; phase?: string; sequence?: number; results: Array<{ id: string }> }; resolve: () => void; resolved: boolean }> = [];
  let hold = true;
  tauri.listen.mockImplementation(async (name: string, callback: Handler) => { handlers.set(name, callback); return vi.fn(); });
  const feed = createShellFeed({ settings: { ui: { searchMode: 'centeredHotkey', lockTopBarHeight: true }, search: {}, quickCommands: { entries: [], history: [] } } });
  tauri.invoke.mockImplementation(feed.wrap(async (command: string, args?: { payload?: never }) => {
    if (command === 'search_engine') return new Promise(() => undefined);
    if (command === 'publish_search_panel' && hold) {
      return new Promise<void>((resolve) => {
        const entry = { payload: args!.payload as never, resolved: false, resolve: () => { entry.resolved = true; resolve(); } };
        started.push(entry);
      });
    }
    return [];
  }, 'top-bar') as never);
  const view = render(TopBar);
  await fireEvent.click(await view.findByRole('button', { name: 'Open search' }));
  await waitFor(() => expect(handlers.has('search-panel:query')).toBe(true));
  return { tauri, handlers, started, release: () => { hold = false; }, view };
}

const searchRow = (name: string) => ({
  id: `file:${name}`, providerId: 'everything', kind: 'file', title: name, subtitle: `C:\\data\\${name}`, path: `C:\\data\\${name}`,
  action: { kind: 'openFile', path: `C:\\data\\${name}` }, terms: [], aliases: [], score: 100, matchReason: 'prefix', recordKey: `rk:${name}`
});

it('review 1: two full publishes of the same sequence and phase are invoked strictly in order; the last stored payload is the newer one', async () => {
  const ctx = await openWithControlledPublish();
  ctx.handlers.get('search-panel:query')!({ payload: { query: 'a', inputSequence: 1 } });
  await waitFor(() => expect(ctx.tauri.invoke.mock.calls.some(([name]) => name === 'search_engine')).toBe(true));
  const sequence = (ctx.tauri.invoke.mock.calls.find(([name]) => name === 'search_engine')![1] as { request: { sequence: number } }).request.sequence;
  const progress = (names: string[], statusMessage: string) => ctx.handlers.get('search-engine:progress')!({ payload: {
    query: 'a', sequence, phase: 'local', results: names.map(searchRow), providerTimings: [], statusMessage, generatedAt: '2026-11-23T10:00:00.000Z'
  } });
  progress(['alpha'], 'one local result');
  progress(['alpha', 'bravo'], '2 local results');
  await new Promise((resolve) => setTimeout(resolve, 100));
  expect(ctx.started, 'only the first (open) publish is in flight; the typing and progress publishes wait for it').toHaveLength(1);
  // Release one at a time; every invoke must start only after the previous one resolved.
  for (let index = 0; index < 5 && ctx.started.length > index; index += 1) {
    expect(ctx.started.slice(0, index).every((entry) => entry.resolved), `invoke ${index + 1} started before invoke ${index} resolved`).toBe(true);
    ctx.started[index].resolve();
    await new Promise((resolve) => setTimeout(resolve, 60));
  }
  expect(ctx.started.length).toBeGreaterThanOrEqual(2);
  expect(ctx.started.at(-1)!.payload.results.map((row) => row.id), 'the last stored payload carries the newest rows').toEqual(['file:alpha', 'file:bravo']);
  ctx.view.unmount();
});

async function openWithPendingSearch() {
  const ctx = await openWithFirstPublishFailing();
  return ctx;
}

it('review 2: a panel query relayed just after a top-bar Escape does not reopen search or start a search', async () => {
  const ctx = await openWithPendingSearch();
  ctx.handlers.get('search-panel:key')!({ payload: 'Escape' });
  await waitFor(() => expect(ctx.count('hide_search_panel')).toBe(1));
  const publishes = ctx.count('publish_search_panel');
  const shows = ctx.count('show_centered_search_panel');
  ctx.handlers.get('search-panel:query')!({ payload: { query: 'late', inputSequence: 1_000 } });
  await new Promise((resolve) => setTimeout(resolve, 150));
  expect(ctx.count('search_engine'), 'an in-flight relay from before the close must not start a search').toBe(0);
  expect(ctx.count('publish_search_panel'), 'nor reopen the panel with a payload').toBe(publishes);
  expect(ctx.count('show_centered_search_panel'), 'the panel is not shown again').toBe(shows);
});

it('review 2: typing from the panel while closed (no recent close) still opens search once the close-suppression window has passed', async () => {
  const ctx = await openWithPendingSearch();
  ctx.handlers.get('search-panel:key')!({ payload: 'Escape' });
  await waitFor(() => expect(ctx.count('hide_search_panel')).toBe(1));
  await new Promise((resolve) => setTimeout(resolve, 700)); // well past the ~300 ms window
  ctx.handlers.get('search-panel:query')!({ payload: { query: 'again', inputSequence: 2_000 } });
  await waitFor(() => expect(ctx.count('search_engine')).toBeGreaterThan(0), { timeout: 4_000 });
});
