// Typing-journey fixture: the PRODUCTION SearchPanelSurface and the PRODUCTION top-bar SearchController share one page.
// The in-page stand-in for Rust does only what Rust does for this journey: relays panel events to the controller,
// forwards `publish_search_panel` payloads to the panel as `search-panel:update` (one macrotask hop), and holds each
// `search_engine` call open until the test answers it, so the "typed, first payload not yet arrived" window is observable.
import '../../../src/app.css';
import { emit } from '@tauri-apps/api/event';
import { mount } from 'svelte';
import SearchPanelSurface from '../../../src/components/SearchPanelSurface.svelte';
import { SearchController } from '../../../src/features/top-bar/topBarSearch.svelte';
import { TopBarRefs } from '../../../src/features/top-bar/topBarRefs';
import { EVENTS } from '../../../src/ipc/events';
import actionFixture from '../../fixtures/search-actions.json';
import { installPageMockIpc } from '../support/pageMockIpc';

type Row = Record<string, unknown>;
type Published = { query: string; phase?: string; sequence?: number; selectedIndex: number; results: Array<{ id: string }> };

const fileRow = (name: string, score: number): Row => ({
  id: `file:${name}`, providerId: 'everything', kind: 'file', title: name, subtitle: `C:\\data\\${name}`, path: `C:\\data\\${name}`,
  action: actionFixture.actions.openFile, terms: [], aliases: [], score, matchReason: 'prefix', recordKey: `rk:${name}`,
  titleHighlightData: [0, 2]
});

/** A row of any kind/provider for the scope scenario (ACC-07); `reserve` marks Rust's per-scope reserve rows. */
const scopedRow = (kind: string, providerId: string, name: string, score: number, reserve = false): Row => {
  const path = kind === 'folder' ? `C:\\data\\${name}` : `C:\\data\\${name}.txt`;
  const actions = actionFixture.actions as Record<string, unknown>;
  const action = kind === 'folder' ? actions.openFolder : kind === 'app' ? actions.openApp : kind === 'setting' ? actions.openSetting : actions.openFile;
  return {
    id: `${kind}:${name}`, providerId, kind, title: name, subtitle: path, path: kind === 'setting' ? undefined : path, action, terms: [], aliases: [],
    score, matchReason: 'prefix', recordKey: `rk:${kind}:${name}`, titleHighlightData: [0, 5], ...(reserve ? { reserve: true } : {})
  };
};

const ledger: Array<{ kind: 'relay' | 'native'; name: string; payload?: unknown }> = [];
const published: Published[] = [];
/** Tiny selection events (SB-11 / FE-08): what Rust relays to the panel as `search-panel:selection`. */
const selections: Array<{ sequence: number; index: number; recordKey?: string }> = [];
const engineCalls: Array<{ query: string; sequence: number }> = [];
const waiting = new Map<string, { sequence: number; resolve: (rows: Row[]) => void }>();
let latest: unknown = null;

const controller = new SearchController({
  refs: new TopBarRefs(),
  closeOtherPanels: async () => undefined,
  revealQuickCommand: async () => undefined,
  openStackPath: async () => undefined,
  openSettings: async () => undefined
});

const ipc = installPageMockIpc({
  get_search_panel_payload: () => latest as never,
  publish_search_panel: ({ payload }: { payload?: unknown }) => {
    latest = payload;
    published.push(payload as Published);
    setTimeout(() => void emit(EVENTS.searchPanelUpdate, payload), 0);
  },
  // New command (Lane F2): Rust relays it to the panel label as `search-panel:selection` (one macrotask hop, like the payload).
  publish_search_panel_selection: ({ selection }: { selection?: { sequence: number; index: number; recordKey?: string } }) => {
    selections.push(selection as never);
    setTimeout(() => void emit('search-panel:selection', selection), 0);
  },
  hide_search_panel: () => { ledger.push({ kind: 'native', name: 'hide_search_panel' }); },
  show_centered_search_panel: () => undefined,
  resize_search_panel: () => undefined,
  open_shell_path: ({ path }: { path?: unknown }) => { ledger.push({ kind: 'native', name: 'open_shell_path', payload: path }); },
  search_engine: ({ request }: { request?: { query: string; sequence: number } }) => new Promise((resolve) => {
    const { query = '', sequence = 0 } = request ?? {};
    engineCalls.push({ query, sequence });
    waiting.set(query, { sequence, resolve: (rows) => resolve({ query, sequence, results: rows, providerTimings: [], health: [], generatedAt: '2026-11-23T10:00:00.000Z' } as never) });
  }),
  relay_shell_event: ({ event }: { event: { event: string; payload?: unknown } }) => {
    ledger.push({ kind: 'relay', name: event.event, payload: event.payload });
    const payload = event.payload as never;
    // Rust relays these to the top bar; the order is the order the panel produced them.
    if (event.event === EVENTS.searchPanelQuery) controller.receivePanelQuery(payload);
    else if (event.event === EVENTS.searchPanelKey) controller.applyKeyboardAction(payload);
    else if (event.event === EVENTS.searchPanelActivate) controller.activateFromPanel(payload);
    else if (event.event === EVENTS.searchPanelSelect) controller.selectVisibleRow(payload);
  }
} as never, { label: 'search-panel', strict: false });

mount(SearchPanelSurface, { target: document.getElementById('surface')! });
void controller.openCentered({ publishCurrentPayload: true });

Object.assign(window, {
  searchTypingFixture: {
    ledger,
    published,
    selections,
    /** Deliver a raw `search-panel:selection` event to the panel (stale-sequence probes). */
    emitSelection: (selection: unknown) => emit('search-panel:selection', selection),
    calls: ipc.calls,
    /** Every `search_engine` request the top bar issued, in order. */
    engineCalls,
    row: fileRow,
    scopedRow,
    pendingQueries: () => [...waiting.keys()],
    /** Answer the held `search_engine` call for `query` with final rows (phase complete). */
    resolve: (query: string, rows: Row[]) => { waiting.get(query)?.resolve(rows); waiting.delete(query); },
    /** An interim `search-engine:progress` payload for the current search, as Rust streams it. */
    progress: (phase: 'local' | 'provider', query: string, rows: Row[], statusMessage = 'Showing search results') => controller.runner.applyProgress({
      query, sequence: controller.runner.queries.currentSequence(), phase, results: rows as never,
      statusMessage, generatedAt: '2026-11-23T10:00:00.000Z'
    }),
    /** Slow-progress stream (FE-07): `count` interim payloads of the current search, `intervalMs` apart; resolves after the last. */
    streamProgress: (query: string, rows: Row[], count: number, intervalMs: number, statusMessage: string) => new Promise<void>((done) => {
      let sent = 0;
      const tick = () => {
        controller.runner.applyProgress({
          query, sequence: controller.runner.queries.currentSequence(), phase: 'local', results: rows as never,
          statusMessage, generatedAt: '2026-11-23T10:00:00.000Z'
        });
        sent += 1;
        if (sent >= count) done(); else setTimeout(tick, intervalMs);
      };
      tick();
    })
  }
});
(window as unknown as { searchTypingReady: boolean }).searchTypingReady = true;
