// Every event the bottom bar listens to, in one place (window-scoped, registered through subscribeAll).
// The window and launcher lists are not events any more: they follow the `taskbar-windows` and
// `taskbar-launchers` state feeds (see `taskbarModel.svelte.ts`).
import { EVENTS } from '../../ipc/events.js';
import { IPC_EVENTS } from '../../ipc/events.js';
import { listenHere, type ListenerRegistration } from '../../ipc/subscriptions';
import { CONTEXT_MENU_OVERLAY_SELECT_EVENT, type ContextMenuOverlaySelection } from '../../lib/contextMenuOverlay';
import {
  TASK_PREVIEW_HIDE_REQUEST_EVENT,
  TASK_PREVIEW_HOVER_ENTER_EVENT,
  type TaskPreviewHideRequest,
  type TaskPreviewHoverEnter
} from '../../lib/taskbarUi';
import { QUICK_LAUNCH_CLOSED_EVENT, type QuickLaunchController } from './taskbarQuickLaunch.svelte';
import type { TaskbarContext } from './taskbarContext';

const TASK_GALLERY_CLOSED_EVENT = EVENTS.taskGalleryClosed;

export type BottomBarEventTargets = {
  bar: TaskbarContext;
  quickLaunch: QuickLaunchController;
  openProcessManager(): void;
  isDisposed(): boolean;
};

export function bottomBarListeners({ bar, quickLaunch, openProcessManager, isDisposed }: BottomBarEventTargets): ListenerRegistration[] {
  return [
    () => listenHere<ContextMenuOverlaySelection>(CONTEXT_MENU_OVERLAY_SELECT_EVENT, (event) => {
      void bar.menus.handleSelection(event.payload).catch((error) => {
        console.error('Failed to apply bottom bar context menu action', error);
      });
    }),
    () => listenHere(IPC_EVENTS.processManagerOpenRequested, () => {
      if (!isDisposed()) openProcessManager();
    }),
    () => listenHere<unknown>(QUICK_LAUNCH_CLOSED_EVENT, (event) => quickLaunch.handleNativeClosed(event.payload)),
    () => listenHere<{ nonce: string | null }>(TASK_GALLERY_CLOSED_EVENT, (event) => bar.gallery.handleNativeClosed(event.payload)),
    () => listenHere<TaskPreviewHoverEnter>(TASK_PREVIEW_HOVER_ENTER_EVENT, (event) => bar.gallery.handleHoverEnter(event.payload)),
    () => listenHere<TaskPreviewHideRequest>(TASK_PREVIEW_HIDE_REQUEST_EVENT, (event) => bar.preview.handleHideRequest(event.payload))
  ];
}
