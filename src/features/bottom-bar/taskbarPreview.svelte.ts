import { hideTaskWindowPreview, showTaskWindowPreview } from '../../lib/taskbarPreview';
import { TASK_PREVIEW_HIDE_DELAY_MS, type TaskPreviewHideRequest } from '../../lib/taskbarUi';
import type { TaskbarWindow } from '../../lib/taskbarWindows';
import { TaskbarWarmClock } from './taskbarWarmClock';

export type PreviewConnector = { hwnd: string; left: number; width: number };

/** Hover (or keyboard focus) preview of a single task window, and the tile it is connected to. */
export class TaskPreviewController {
  connector = $state.raw<PreviewConnector | null>(null);
  root: HTMLElement | null = null;
  readonly clock: TaskbarWarmClock;
  #showTimer: number | null = null;
  #hideTimer: number | null = null;
  #generation = 0;
  /** Generation of the latest hide: a show dispatched before it must never reconnect a tile. */
  #hideGeneration = 0;
  #connectedRequestId = 0;
  #latestShowRequestId = 0;
  /** The tile whose keyboard focus queued the preview: only its blur may schedule the hide. */
  #focusOwnerHwnd: string | null = null;
  #pointerModality = false;

  constructor(clock: TaskbarWarmClock = new TaskbarWarmClock()) {
    this.clock = clock;
  }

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

  /** Hide now. No request id: Rust hides unconditionally, so this costs one IPC and never waits on an allocation. */
  hide = async () => {
    this.clearShowTimer();
    this.clearHideTimer();
    this.#generation += 1;
    this.#hideGeneration = this.#generation;
    this.#latestShowRequestId = 0;
    this.#focusOwnerHwnd = null;
    this.clock.setPreviewActive(false);
    this.connector = null;
    try {
      await hideTaskWindowPreview();
    } catch (error) {
      console.error('Failed to hide task preview', error);
    }
  };

  scheduleHide = () => {
    this.clearShowTimer();
    this.clearHideTimer();
    this.#hideTimer = window.setTimeout(() => {
      this.#hideTimer = null;
      void this.hide();
    }, TASK_PREVIEW_HIDE_DELAY_MS);
  };

  handleHideRequest = (request: TaskPreviewHideRequest) => {
    if (request.mode === 'schedule') {
      this.scheduleHide();
      return;
    }
    void this.hide();
  };

  /** Keyboard focus left a tile: hide the preview its focus queued (a mouse hover owns its own hide). */
  handleBlur(hwnd: string) {
    if (this.#focusOwnerHwnd !== hwnd) return;
    this.#focusOwnerHwnd = null;
    this.scheduleHide();
  }

  /**
   * Last input device (`:focus-visible` semantics, tracked here because the engines disagree about programmatic
   * focus): a press makes the next focus a mouse focus, any key makes it a keyboard focus.
   */
  setPointerModality(pointer: boolean) {
    this.#pointerModality = pointer;
  }

  /** Keyboard focus (never a mouse click) queues the preview like a hover, with the cold or warm delay. */
  queueForFocus(taskWindow: TaskbarWindow, button: HTMLButtonElement) {
    if (this.#pointerModality) return;
    this.queue(taskWindow, button);
    this.#focusOwnerHwnd = taskWindow.hwnd;
  }

  #connect(requestId: number, taskWindow: TaskbarWindow, rect: DOMRect) {
    const barRect = this.root!.getBoundingClientRect();
    this.#connectedRequestId = requestId;
    this.connector = { hwnd: taskWindow.hwnd, left: rect.left - barRect.left, width: rect.width };
  }

  queue(taskWindow: TaskbarWindow, button: HTMLButtonElement | null) {
    if (!button) return;
    this.clearShowTimer();
    this.clearHideTimer();
    this.#focusOwnerHwnd = null;
    const generation = ++this.#generation;
    // Cold hovers dwell, warm ones (a preview/gallery is up or just closed) switch almost at once.
    const delay = this.clock.delay();
    this.#showTimer = window.setTimeout(async () => {
      this.#showTimer = null;
      if (!button.isConnected) return;
      // Measure now: the strip may have reflowed during the dwell.
      const rect = button.getBoundingClientRect();
      try {
        this.clock.setPreviewActive(true);
        const requestId = await showTaskWindowPreview({
          hwnd: taskWindow.hwnd,
          title: taskWindow.title,
          processName: taskWindow.processName,
          iconUrl: taskWindow.iconUrl,
          isMinimized: taskWindow.isMinimized,
          anchorLeft: rect.left,
          anchorWidth: rect.width
        });
        if (generation < this.#hideGeneration || !this.root || !button.isConnected) return;
        if (requestId > this.#latestShowRequestId) this.#latestShowRequestId = requestId;
        // A newer hover owns the connector once its own show returns; an older show that finishes first only
        // keeps its tile connected meanwhile, and never takes over from a newer id.
        if (generation === this.#generation || (requestId === this.#latestShowRequestId && requestId > this.#connectedRequestId)) {
          this.#connect(requestId, taskWindow, rect);
        }
      } catch (error) {
        console.error(`Failed to show preview for ${taskWindow.hwnd}`, error);
      }
    }, delay);
  }
}
