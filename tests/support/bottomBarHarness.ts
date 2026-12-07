// Harness for BottomBar behaviour tests. Mocks only the @tauri-apps/api boundary (through tests/components/setup.ts):
// invoke goes to a strict-off IPC ledger and every listener, whichever listen() flavour registers it, lands on one bus.
import { createMockEvents, createMockIpc, type MockEvents, type MockIpc } from './mockIpc';
import { tauriMocks } from '../components/setup';
import { createUiStateIpc, type UiStateIpc } from './uiStateIpc';
import type { FakeStateFeed } from './mockStateFeed';

export interface TaskWindow {
  hwnd: string; title: string; processName: string; processId: number | null; iconUrl: string;
  isActive: boolean; isMinimized: boolean; activityState: string; attentionState: string; toastCount: number;
}
export const ICON = 'http://icon.localhost/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa';
export const win = (hwnd: string, overrides: Partial<TaskWindow> = {}): TaskWindow => ({
  hwnd, title: `Window ${hwnd}`, processName: `Proc${hwnd}`, processId: Number(hwnd) + 1000, iconUrl: ICON,
  isActive: false, isMinimized: false, activityState: 'idle', attentionState: 'idle', toastCount: 0, ...overrides
});
export interface Launcher { id: string; name: string; shortcutPath: string; targetPath: string | null; iconUrl: string }
export const launcher = (name: string): Launcher => ({
  id: `l-${name}`, name, shortcutPath: `C:\\Taskbar\\${name}.lnk`, targetPath: `C:\\Apps\\${name}.exe`, iconUrl: ICON
});

export interface BottomBarEnv {
  ipc: MockIpc;
  events: MockEvents;
  settings: Record<string, any>;
  /** The Rust-owned UI state (launcher order, themes, preferences). */
  uiState: UiStateIpc;
  windows: TaskWindow[];
  launchers: Launcher[];
  /** The state-feed server (window `bottom-bar`): `settings`, `taskbar-windows`, `taskbar-launchers` and `ui-state`. */
  feed: FakeStateFeed;
  commands(): string[];
  /** Rust publishes a new window list on the `taskbar-windows` feed. */
  snapshot(windows: TaskWindow[]): Promise<void>;
}

export function installBottomBarEnv(options: { windows?: TaskWindow[]; launchers?: Launcher[]; lockHeight?: boolean } = {}): BottomBarEnv {
  const tauri = tauriMocks();
  const events = createMockEvents();
  let previewId = 0;
  const settings = { ui: { lockBottomBarHeight: options.lockHeight ?? true, bottomBarHeightLogical: 32.4 }, search: {}, quickCommands: { entries: [], history: [] } };
  const env = { windows: options.windows ?? [], launchers: options.launchers ?? [] } as Pick<BottomBarEnv, 'windows' | 'launchers'>;
  const uiState = createUiStateIpc(events, 'bottom-bar');
  const feed = uiState.feed;
  feed.publish('taskbar-windows', { windows: env.windows });
  feed.publish('taskbar-launchers', env.launchers);
  // Settings are the Rust `settings` topic (no pull): the first frame of the bar's subscription.
  feed.publish('settings', settings);
  const handlers: Record<string, (args: any) => unknown> = {
    ...uiState.handlers,
    request_taskbar_windows_refresh: () => undefined,
    allocate_task_preview_request_id: () => ++previewId,
    // H4: show allocates natively when requestId is omitted and RETURNS the id it used; hide takes no id.
    show_task_window_preview: ({ request }) => (request as { requestId?: number }).requestId ?? ++previewId,
    hide_task_window_preview: () => undefined,
    resize_shell_bar: ({ request }) => request,
    save_shell_bar_height: ({ request }) => {
      const saved = { ...settings, ui: { ...settings.ui, bottomBarHeightLogical: (request as { heightLogical: number }).heightLogical } };
      feed.publish('settings', saved);
      return saved;
    },
    show_task_gallery: () => null
  };
  const ipc = createMockIpc(handlers as never, { strict: false });
  tauri.invoke.mockImplementation(ipc.invoke);
  tauri.listen.mockImplementation(events.listen);
  tauri.emitTo.mockImplementation(events.emitTo);
  try { localStorage.clear(); } catch { /* storage unavailable */ }
  const captured = new WeakMap<Element, Set<number>>();
  HTMLElement.prototype.setPointerCapture = function (this: HTMLElement, id: number) { captured.set(this, (captured.get(this) ?? new Set()).add(id)); };
  HTMLElement.prototype.releasePointerCapture = function (this: HTMLElement, id: number) { captured.get(this)?.delete(id); };
  HTMLElement.prototype.hasPointerCapture = function (this: HTMLElement, id: number) { return captured.get(this)?.has(id) ?? false; };
  Element.prototype.scrollIntoView = () => undefined;
  return {
    ...env, ipc, events, settings, uiState, feed,
    get windows() { return env.windows; },
    set windows(next: TaskWindow[]) { env.windows = next; feed.publish('taskbar-windows', { windows: next }); },
    get launchers() { return env.launchers; },
    set launchers(next: Launcher[]) { env.launchers = next; feed.publish('taskbar-launchers', next); },
    commands: () => ipc.calls.map((call) => call.command),
    snapshot: async (windows: TaskWindow[]) => { env.windows = windows; feed.publish('taskbar-windows', { windows }); }
  } as BottomBarEnv;
}
