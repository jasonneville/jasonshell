import { allocateTaskPreviewRequestId, hideTaskWindowPreview, showTaskWindowPreview } from '../../lib/taskbarPreview';
import { TASK_PREVIEW_DELAY_MS, TASK_PREVIEW_HIDE_DELAY_MS, type TaskPreviewHideRequest } from '../../lib/taskbarUi';
import type { TaskbarWindow } from '../../lib/taskbarWindows';

export type PreviewConnector = { hwnd: string; left: number; width: number; color: string };

/** Hover preview of a single task window, and the connector tab drawn between the tile and the preview. */
export class TaskPreviewController {
  connector = $state.raw<PreviewConnector | null>(null);
  root: HTMLElement | null = null;
  #showTimer: number | null = null;
  #hideTimer: number | null = null;
  #generation = 0;
  #connectedRequestId = 0;
  #latestShowRequestId = 0;

  clearShowTimer = () => {
    if (this.#showTimer !== null) {
      window.clearTimeout(this.#showTimer);
      this.#showTimer = null;
    }
  };

  clearHideTimer = () => {
    if (this.#hideTimer !== null) {
      window.clearTimeout(this.#hideTimer);
      this.#hideTimer = null;
    }
  };

  dispose() {
    this.clearShowTimer();
    this.clearHideTimer();
  }

  hide = async () => {
    this.clearShowTimer();
    this.clearHideTimer();
    this.#generation += 1;
    this.#latestShowRequestId = 0;
    const hideGeneration = this.#generation;
    try {
      const requestId = await allocateTaskPreviewRequestId();
      await hideTaskWindowPreview(requestId);
      if (hideGeneration === this.#generation) this.connector = null;
    } catch (error) {
      console.error('Failed to hide task preview', error);
    }
  };

  scheduleHide = () => {
    this.clearShowTimer();
    this.clearHideTimer();
    this.#hideTimer = window.setTimeout(() => {
      void this.hide();
      this.#hideTimer = null;
    }, TASK_PREVIEW_HIDE_DELAY_MS);
  };

  handleHideRequest = (request: TaskPreviewHideRequest) => {
    if (request.mode === 'schedule') {
      this.scheduleHide();
      return;
    }
    void this.hide();
  };

  #connect(requestId: number, taskWindow: TaskbarWindow, rect: DOMRect, button: HTMLButtonElement) {
    const barRect = this.root!.getBoundingClientRect();
    this.#connectedRequestId = requestId;
    this.connector = {
      hwnd: taskWindow.hwnd,
      left: rect.left - barRect.left,
      width: rect.width,
      color: getComputedStyle(button).backgroundColor
    };
  }

  queue(taskWindow: TaskbarWindow, event: MouseEvent) {
    const button = event.currentTarget as HTMLButtonElement | null;
    if (!button) return;
    this.clearShowTimer();
    this.clearHideTimer();
    const generation = ++this.#generation;
    const rect = button.getBoundingClientRect();
    this.#showTimer = window.setTimeout(async () => {
      try {
        const requestId = await allocateTaskPreviewRequestId();
        if (generation !== this.#generation) return;
        this.#latestShowRequestId = requestId;
        await showTaskWindowPreview({
          requestId,
          hwnd: taskWindow.hwnd,
          title: taskWindow.title,
          processName: taskWindow.processName,
          iconUrl: taskWindow.iconUrl,
          isMinimized: taskWindow.isMinimized,
          anchorLeft: rect.left,
          anchorWidth: rect.width
        });
        if (generation !== this.#generation) {
          // An older show may finish while the next hover is still pending. Keep its tile connected
          // until the newer native show takes ownership; never hide here, because a newer request
          // may already have displayed its preview.
          if (requestId === this.#latestShowRequestId && requestId > this.#connectedRequestId && this.root && button.isConnected) {
            this.#connect(requestId, taskWindow, rect, button);
          }
        }
        if (generation === this.#generation && this.root && button.isConnected) {
          this.#generation += 1;
          this.#connect(requestId, taskWindow, rect, button);
        }
      } catch (error) {
        console.error(`Failed to show preview for ${taskWindow.hwnd}`, error);
      }
      this.#showTimer = null;
    }, TASK_PREVIEW_DELAY_MS);
  }
}
