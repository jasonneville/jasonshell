// Harness for BottomBar behaviour tests. Mocks only the @tauri-apps/api boundary (through tests/components/setup.ts):
// invoke goes to a strict-off IPC ledger and every listener, whichever listen() flavour registers it, lands on one bus.
import { createMockEvents, createMockIpc, type MockEvents, type MockIpc } from './mockIpc';
import { tauriMocks } from '../components/setup';
import { createUiStateIpc, type UiStateIpc } from './uiStateIpc';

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
  commands(): string[];
  snapshot(windows: TaskWindow[], sequence?: number): Promise<void>;
}

export function installBottomBarEnv(options: { windows?: TaskWindow[]; launchers?: Launcher[]; lockHeight?: boolean } = {}): BottomBarEnv {
  const tauri = tauriMocks();
  const events = createMockEvents();
  let previewId = 0;
  let sequence = 0;
  const settings = { ui: { lockBottomBarHeight: options.lockHeight ?? true, bottomBarHeightLogical: 32.4 }, search: {}, quickCommands: { entries: [], history: [] } };
  const env = { windows: options.windows ?? [], launchers: options.launchers ?? [] } as Pick<BottomBarEnv, 'windows' | 'launchers'>;
  const uiState = createUiStateIpc(events);
  const handlers: Record<string, (args: any) => unknown> = {
    ...uiState.handlers,
    list_open_task_windows: () => env.windows,
    list_pinned_taskbar_apps: () => env.launchers,
    load_shell_settings: () => settings,
    allocate_task_preview_request_id: () => ++previewId,
    resize_shell_bar: ({ request }) => request,
    save_shell_bar_height: ({ request }) => ({ ...settings, ui: { ...settings.ui, bottomBarHeightLogical: (request as { heightLogical: number }).heightLogical } }),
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
    ...env, ipc, events, settings, uiState,
    get windows() { return env.windows; },
    set windows(next: TaskWindow[]) { env.windows = next; },
    get launchers() { return env.launchers; },
    set launchers(next: Launcher[]) { env.launchers = next; },
    commands: () => ipc.calls.map((call) => call.command),
    snapshot: (windows: TaskWindow[], seq?: number) => events.emit('taskbar:windows-snapshot', { sequence: seq ?? ++sequence + 1000, windows })
  } as BottomBarEnv;
}
