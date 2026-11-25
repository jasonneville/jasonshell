// Shared harness for TopBar/BottomBar behaviour tests. Mocks only the @tauri-apps/api boundary
// (core.invoke + event.listen/emitTo through tests/components/setup.ts). Every listener registered through
// the global, window-scoped or webview-scoped `listen` lands on one in-memory event bus, so a later switch
// of the routing API does not change what tests observe.
import { vi } from 'vitest';
import { createMockEvents, createMockIpc, type MockEvents, type MockIpc } from './mockIpc';
import { tauriMocks } from '../components/setup';
import { createUiStateIpc, type UiStateIpc } from './uiStateIpc';

export const GENERATED_AT = '2026-11-23T10:00:00.000Z';

export type Row = Record<string, unknown>;

export function searchRow(id: string, kind: string, action: Row, extra: Row = {}): Row {
  return {
    id, providerId: 'apps', kind, title: `Title ${id}`, subtitle: 'sub', action, terms: [], aliases: [],
    score: 500, matchReason: 'prefix', recordKey: id, ...extra
  };
}

export function searchResponse(request: { query: string; sequence: number }, results: Row[]) {
  return { query: request.query, sequence: request.sequence, results, providerTimings: [], health: [], generatedAt: GENERATED_AT };
}

export const dragDrop = { handlers: new Set<(event: { payload: unknown }) => void>() };
export const onDragDropEvent = async (handler: (event: { payload: unknown }) => void) => {
  dragDrop.handlers.add(handler);
  return () => { dragDrop.handlers.delete(handler); };
};

export interface TopBarEnv {
  ipc: MockIpc;
  events: MockEvents;
  settings: Record<string, any>;
  /** The Rust-owned UI state (themes, preferences, orders) behind `save_ui_state` and the `ui-state` feed. */
  uiState: UiStateIpc;
  /** The state-feed server (window `top-bar`): `ui-state`, `stack-pins`, `taskbar-windows`, `taskbar-launchers`. */
  feed: UiStateIpc['feed'];
  /** Rust publishes a new pin list on the `stack-pins` feed. */
  setPins(pins: Array<{ id: string; name: string; path: string }>): void;
  /** Commands invoked so far, in order. */
  commands(): string[];
  published(): Array<Record<string, any>>;
}

export interface TopBarEnvOptions {
  settings?: Record<string, any>;
  pins?: Array<{ id: string; name: string; path: string }>;
}

export function installTopBarEnv(options: TopBarEnvOptions = {}): TopBarEnv {
  const tauri = tauriMocks();
  const events = createMockEvents();
  dragDrop.handlers.clear();
  let pins = options.pins ?? [];
  const settings = {
    ui: { searchMode: 'centeredHotkey', lockTopBarHeight: true, topBarHeightLogical: 23.4, ...(options.settings?.ui ?? {}) },
    search: {}, quickCommands: { entries: [], history: [] }
  };
  const uiState = createUiStateIpc(events);
  const feed = uiState.feed;
  const publishPins = () => feed.publish('stack-pins', pins);
  feed.publish('taskbar-windows', { windows: [] });
  feed.publish('taskbar-launchers', []);
  // The bar also follows the speech status (mic control) and the run history; both start idle/empty.
  feed.publish('speech-status', { status: 'idle', nonce: null });
  feed.publish('quick-command-history', []);
  // Settings are the Rust `settings` topic (no pull): the first frame of the bar's subscription.
  feed.publish('settings', settings);
  publishPins();
  const handlers: Record<string, (args: any) => unknown> = {
    ...uiState.handlers,
    // Rust notifies the `stack-pins` topic after every committed pin change; the returned list is a convenience.
    pin_stack_folder: ({ path }) => { pins = [...pins, { id: `pin-${path}`, name: String(path).split(/[\\/]/).pop() ?? '', path: String(path) }]; publishPins(); return pins; },
    unpin_stack_folder: ({ path }) => { pins = pins.filter((pin) => pin.path !== path); publishPins(); return pins; },
    reorder_pinned_stack_folders: ({ orderedPaths }) => {
      const byPath = new Map(pins.map((pin) => [pin.path, pin]));
      pins = (orderedPaths as string[]).map((path) => byPath.get(path)!).filter(Boolean);
      publishPins();
      return pins;
    },
    resize_shell_bar: ({ request }) => request,
    save_shell_bar_height: ({ request }) => {
      const saved = { ...settings, ui: { ...settings.ui, [(request as { edge: string }).edge === 'top' ? 'topBarHeightLogical' : 'bottomBarHeightLogical']: (request as { heightLogical: number }).heightLogical } };
      feed.publish('settings', saved);
      return saved;
    },
    toggle_stack_popup: () => true
  };
  const ipc = createMockIpc(handlers as never, { strict: false });
  tauri.invoke.mockImplementation(ipc.invoke);
  tauri.listen.mockImplementation(events.listen);
  bus.current = events;
  // jsdom has no layout: pin reveal scrolls the new pin into view.
  Element.prototype.scrollIntoView = () => undefined;
  const captured = new WeakMap<Element, Set<number>>();
  HTMLElement.prototype.setPointerCapture = function (this: HTMLElement, id: number) { captured.set(this, (captured.get(this) ?? new Set()).add(id)); };
  HTMLElement.prototype.releasePointerCapture = function (this: HTMLElement, id: number) { captured.get(this)?.delete(id); };
  HTMLElement.prototype.hasPointerCapture = function (this: HTMLElement, id: number) { return captured.get(this)?.has(id) ?? false; };
  try { localStorage.clear(); } catch { /* storage unavailable */ }
  tauri.emitTo.mockImplementation(events.emitTo);
  return {
    ipc, events, settings, uiState, feed,
    setPins(next) { pins = next; publishPins(); },
    commands: () => ipc.calls.map((call) => call.command),
    published: () => ipc.argsOf('publish_search_panel').map((args) => args.payload as Record<string, any>)
  };
}

/** jsdom has no PointerEvent: a MouseEvent carrying pointerId/isPrimary reaches the same handlers. */
export function pointerEvent(type: string, init: { x?: number; y?: number; pointerId?: number; button?: number; isPrimary?: boolean } = {}) {
  const event = new MouseEvent(type, { bubbles: true, cancelable: true, clientX: init.x ?? 0, clientY: init.y ?? 0, button: init.button ?? 0 });
  Object.defineProperties(event, { pointerId: { value: init.pointerId ?? 1 }, isPrimary: { value: init.isPrimary ?? true } });
  return event;
}

/** Deterministic layout: every element is 40px wide, placed by its index among its siblings. */
export function stubSiblingRects() {
  const original = Element.prototype.getBoundingClientRect;
  Element.prototype.getBoundingClientRect = function (this: Element) {
    // Tooltip bubbles are siblings of their buttons but take no layout space.
    const index = this.parentElement
      ? Array.from(this.parentElement.children).filter((child) => child.getAttribute('role') !== 'tooltip').indexOf(this)
      : 0;
    const left = index * 40;
    return { x: left, y: 0, left, top: 0, right: left + 40, bottom: 20, width: 40, height: 20, toJSON: () => ({}) } as DOMRect;
  };
  return () => { Element.prototype.getBoundingClientRect = original; };
}

export const bus:{ current: MockEvents | null } = { current: null };
export const eventMockFactory = async () => {
  const { tauriMocks: mocks } = await import('../components/setup');
  const harness = await import('./topBarHarness');
  return {
    listen: mocks().listen,
    emitTo: mocks().emitTo,
    // Setup's global `emit` is an inert vi.fn(); surfaces that broadcast to themselves need a delivering one.
    emit: async (name: string, payload?: unknown) => { await harness.bus.current?.emit(name, payload); }
  };
};
export const windowMockFactory = async () => {
  const { tauriMocks: mocks } = await import('../components/setup');
  const harness = await import('./topBarHarness');
  return { getCurrentWindow: () => ({ label: 'top-bar', listen: mocks().listen, onDragDropEvent: harness.onDragDropEvent }) };
};
export const webviewMockFactory = async () => {
  const { tauriMocks: mocks } = await import('../components/setup');
  return { getCurrentWebviewWindow: () => ({ label: 'top-bar', listen: (name: string, callback: unknown, opts?: unknown) => mocks().listen(name, callback, opts) }) };
};
export { vi };
