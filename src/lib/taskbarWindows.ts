import { invoke } from '../ipc/invoke.js';
import { latestInvoke } from './ipcLane.js';
import { IPC_COMMANDS } from '../ipc/commands.js';

type TaskbarWindowPayload = {
  hwnd: string | number | bigint;
  title: string;
  processId?: number | null;
  processName: string;
  iconUrl: string;
  isActive: boolean;
  isMinimized: boolean;
  activityState?: TaskbarWindowActivityState;
  attentionState?: TaskbarWindowAttentionState;
  toastCount?: number;
  monitorKey?: string;
};

export type TaskbarWindowActivityState = 'idle' | 'busy';
export type TaskbarWindowAttentionState = 'idle' | 'requested';

export type TaskbarWindow = {
  hwnd: string;
  title: string;
  processId: number | null;
  processName: string;
  iconUrl: string;
  isActive: boolean;
  isMinimized: boolean;
  activityState: TaskbarWindowActivityState;
  attentionState: TaskbarWindowAttentionState;
  toastCount: number;
  /** Monitor device (`\\.\DISPLAYn`) while the secondary-monitor strips are on; empty or absent otherwise. */
  monitorKey?: string;
};

export type TaskbarProcessWindow = {
  hwnd: string;
  title: string;
  processId: number | null;
  isActive: boolean;
};

export function normalizeTaskbarWindow(window: TaskbarWindowPayload): TaskbarWindow {
  const toastCount = safeCount(window.toastCount);
  return {
    ...window,
    hwnd: String(window.hwnd),
    processId: typeof window.processId === 'number' ? window.processId : null,
    activityState: window.activityState === 'busy' ? 'busy' : 'idle',
    attentionState: window.attentionState === 'requested' ? 'requested' : 'idle',
    toastCount
  };
}

export function safeCount(value: unknown, max = 9999): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) return 0;
  return Math.min(max, Math.max(0, Math.floor(value)));
}
export async function listTaskbarProcessWindows(): Promise<TaskbarProcessWindow[]> {
  const windows = await invoke<Array<Omit<TaskbarProcessWindow, 'processId'> & { processId?: number }>>(
    IPC_COMMANDS.listTaskbarProcessWindows
  );
  return windows.map((window) => ({
    ...window,
    hwnd: String(window.hwnd),
    processId: typeof window.processId === 'number' ? window.processId : null
  }));
}

export function activateTaskWindow(hwnd: string, minimizeIfActive = false): Promise<void> {
  // Latest wins: a click superseded by a newer one is dropped, never replayed
  // (the native lane drops superseded activations the same way).
  return latestInvoke('task-activate', () =>
    invoke<void>(IPC_COMMANDS.activateTaskWindow, { hwnd, minimizeIfActive })
  );
}

export function maximizeTaskWindow(hwnd: string): Promise<void> {
  return invoke(IPC_COMMANDS.maximizeTaskWindow, { hwnd });
}

export function closeTaskWindow(hwnd: string): Promise<void> {
  return invoke(IPC_COMMANDS.closeTaskWindow, { hwnd });
}

/** Starts a new instance of the window's app; Rust resolves the executable from the hwnd (the renderer has no path). */
export function launchTaskWindowInstance(hwnd: string): Promise<void> {
  return invoke(IPC_COMMANDS.launchTaskWindowInstance, { hwnd });
}

export function requestTaskbarWindowsRefresh(): Promise<void> {
  return invoke(IPC_COMMANDS.requestTaskbarWindowsRefresh);
}
