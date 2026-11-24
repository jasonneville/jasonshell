// Every event the bottom bar listens to, in one place (window-scoped, registered through subscribeAll).
import { EVENTS } from '../../ipc/events.js';
import { IPC_EVENTS } from '../../ipc/events.js';
import { listenHere, type ListenerRegistration } from '../../ipc/subscriptions';
import { CONTEXT_MENU_OVERLAY_SELECT_EVENT, type ContextMenuOverlaySelection } from '../../lib/contextMenuOverlay';
import {
  TASKBAR_REFRESH_LAUNCHERS_EVENT,
  TASK_PREVIEW_HIDE_REQUEST_EVENT,
  TASK_PREVIEW_HOVER_ENTER_EVENT,
  type TaskPreviewHideRequest,
  type TaskPreviewHoverEnter
} from '../../lib/taskbarUi';
import { requestTaskbarWindowsRefresh, type TaskbarWindow } from '../../lib/taskbarWindows';
import { QUICK_LAUNCH_CLOSED_EVENT, type QuickLaunchController } from './taskbarQuickLaunch.svelte';
import type { TaskbarContext } from './taskbarContext';

const TASKBAR_WINDOWS_SNAPSHOT_EVENT = EVENTS.taskbarWindowsSnapshot;
const TASKBAR_REFRESH_WINDOWS_EVENT = EVENTS.taskbarRefreshWindows;
const TASK_GALLERY_CLOSED_EVENT = EVENTS.taskGalleryClosed;

export type BottomBarEventTargets = {
  bar: TaskbarContext;
  quickLaunch: QuickLaunchController;
  onSnapshot(payload: { sequence: number; windows: TaskbarWindow[] }): void;
  openProcessManager(): void;
  isDisposed(): boolean;
};

export function bottomBarListeners({ bar, quickLaunch, onSnapshot, openProcessManager, isDisposed }: BottomBarEventTargets): ListenerRegistration[] {
  return [
    () => listenHere<ContextMenuOverlaySelection>(CONTEXT_MENU_OVERLAY_SELECT_EVENT, (event) => {
      void bar.menus.handleSelection(event.payload).catch((error) => {
        console.error('Failed to apply bottom bar context menu action', error);
      });
    }),
    () => listenHere(IPC_EVENTS.processManagerOpenRequested, () => {
      if (!isDisposed()) openProcessManager();
    }),
    () => listenHere<{ sequence: number; windows: TaskbarWindow[] }>(TASKBAR_WINDOWS_SNAPSHOT_EVENT, (event) => onSnapshot(event.payload)),
    () => listenHere(TASKBAR_REFRESH_WINDOWS_EVENT, () => {
      void requestTaskbarWindowsRefresh();
    }),
    () => listenHere<unknown>(QUICK_LAUNCH_CLOSED_EVENT, (event) => quickLaunch.handleNativeClosed(event.payload)),
    () => listenHere<{ nonce: string | null }>(TASK_GALLERY_CLOSED_EVENT, (event) => bar.gallery.handleNativeClosed(event.payload)),
    () => listenHere(TASKBAR_REFRESH_LAUNCHERS_EVENT, () => {
      void bar.model.loadLaunchers();
    }),
    () => listenHere<TaskPreviewHoverEnter>(TASK_PREVIEW_HOVER_ENTER_EVENT, (event) => bar.gallery.handleHoverEnter(event.payload)),
    () => listenHere<TaskPreviewHideRequest>(TASK_PREVIEW_HIDE_REQUEST_EVENT, (event) => bar.preview.handleHideRequest(event.payload))
  ];
}
