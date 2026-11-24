import { operationErrorMessage } from './stackBrowserHelpers';
import type { StackBrowserApi } from './stackBrowserApi';
import type { StackPopupCore } from './popupCore.svelte';

const STACK_POPUP_MIN_WIDTH = 560;
const STACK_POPUP_MIN_HEIGHT = 280;

type ResizeDrag = { pointerId: number; startX: number; startY: number; startWidth: number; startHeight: number };

/** The bottom-right resize grip: pointer drag to a frame-coalesced, serialized native resize. */
export class ResizeController {
  drag = $state.raw<ResizeDrag | null>(null);

  private pending: { width: number; height: number; persist: boolean } | null = null;
  private frame: number | null = null;
  private chain: Promise<void> = Promise.resolve();

  constructor(private readonly core: StackPopupCore, private readonly api: StackBrowserApi) {}

  dispose(): void {
    if (this.frame !== null) window.cancelAnimationFrame(this.frame);
  }

  begin = (event: PointerEvent): void => {
    event.preventDefault();
    event.stopPropagation();
    this.drag = {
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      startWidth: window.innerWidth,
      startHeight: window.innerHeight
    };
    this.core.dom.resizeGrip?.setPointerCapture(event.pointerId);
  };

  private size(drag: ResizeDrag, event: PointerEvent): { width: number; height: number } {
    return {
      width: Math.max(STACK_POPUP_MIN_WIDTH, Math.round(drag.startWidth + event.clientX - drag.startX)),
      height: Math.max(STACK_POPUP_MIN_HEIGHT, Math.round(drag.startHeight + event.clientY - drag.startY))
    };
  }

  move = (event: PointerEvent): void => {
    const drag = this.drag;
    if (!drag || event.pointerId !== drag.pointerId) return;
    event.preventDefault();
    const { width, height } = this.size(drag, event);
    this.schedule(width, height, false);
  };

  end = (event: PointerEvent): void => {
    const drag = this.drag;
    if (!drag || event.pointerId !== drag.pointerId) return;
    event.preventDefault();
    this.core.dom.resizeGrip?.releasePointerCapture(event.pointerId);
    const { width, height } = this.size(drag, event);
    this.drag = null;
    this.schedule(width, height, true);
  };

  private schedule(width: number, height: number, persist: boolean): void {
    this.pending = { width, height, persist: this.pending?.persist || persist };
    if (this.frame !== null) return;
    this.frame = window.requestAnimationFrame(() => {
      this.frame = null;
      const request = this.pending;
      this.pending = null;
      if (!request) return;
      this.chain = this.chain
        .catch(() => undefined)
        .then(() => this.api.resizePopup(request.width, request.height, request.persist))
        .then(() => this.core.c.viewport.updateSoon())
        .catch((error) => {
          console.error('Failed to resize stack popup', error);
          this.core.errorMessage = operationErrorMessage(error, 'Resize unavailable');
        });
    });
  }
}
