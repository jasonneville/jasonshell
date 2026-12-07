import { EVENTS } from '../ipc/events.js';
import type { TaskbarWindow } from './taskbarWindows';

export const TASK_PREVIEW_HOVER_ENTER_EVENT = EVENTS.taskPreviewHoverEnter;
export const TASK_PREVIEW_HIDE_REQUEST_EVENT = EVENTS.taskPreviewHideRequest;
/** Hover dwell before a preview/gallery opens from cold. */
export const TASK_PREVIEW_DELAY_MS = 180;
/** Dwell while warm: a preview or gallery is shown, or one was hidden within `TASK_PREVIEW_WARM_WINDOW_MS`. */
export const TASK_PREVIEW_WARM_DELAY_MS = 30;
export const TASK_PREVIEW_WARM_WINDOW_MS = 400;
export const TASK_PREVIEW_HIDE_DELAY_MS = 250;

export type TaskPreviewHideRequestMode = 'schedule' | 'immediate';

export type TaskPreviewHoverEnter =
  | { source: 'gallery'; nonce: string }
  | { source: 'preview' };

export type TaskPreviewHideRequest = {
  mode: TaskPreviewHideRequestMode;
  preserveGallery?: boolean;
};

export type TaskbarWindowsSnapshotPayload = {
  sequence: number;
  windows: TaskbarWindow[];
};

export function shouldDeferTaskGalleryClose(
  transitionNonce: string | null,
  openNonce: string | null
) {
  return transitionNonce !== null && transitionNonce === openNonce;
}

export function shouldCancelTaskGalleryClose(
  event: TaskPreviewHoverEnter,
  openNonce: string | null
) {
  return event.source === 'preview' || event.nonce === openNonce;
}

export function acknowledgeTaskGalleryTransition(
  transitionNonce: string | null,
  enteredNonce: string
) {
  return transitionNonce === enteredNonce ? null : transitionNonce;
}

export function taskWindowLabel(taskWindow: TaskbarWindow) {
  return taskWindow.title || taskWindow.processName;
}

export function taskWindowActionLabel(taskWindow: TaskbarWindow) {
  return `${taskWindow.isActive ? 'Minimize' : 'Focus'} ${taskWindowLabel(taskWindow)}`;
}
