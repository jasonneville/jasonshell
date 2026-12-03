import { DEFAULT_LIST_WIDTH } from './commandEditor';

const LIST_WIDTH_MIN = 128;
const LIST_WIDTH_MAX = 420;

export type ListResizeHost = {
  width(): number;
  setWidth(width: number): void;
  panelElement(): HTMLElement | undefined;
  /** A structural save or a pointer reorder is in progress: no resize starts. */
  blocked(): boolean;
  /** Persist the new width; `previous` is the rollback width. */
  save(previous: number): void;
};

/** The saved-commands pane's resize grip: pointer capture, clamped width, saved once on release, restored on pointer-cancel (no Esc handling). */
export class CommandListResizeController {
  #pointerId: number | null = null;
  #startWidth = DEFAULT_LIST_WIDTH;
  readonly #host: ListResizeHost;

  constructor(host: ListResizeHost) {
    this.#host = host;
  }

  get active(): boolean {
    return this.#pointerId !== null;
  }

  start = (event: PointerEvent) => {
    if (this.#host.blocked()) return;
    event.preventDefault();
    this.#startWidth = this.#host.width();
    this.#pointerId = event.pointerId;
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
  };

  move = (event: PointerEvent) => {
    const panel = this.#host.panelElement();
    if (this.#pointerId !== event.pointerId || !panel) return;
    const panelLeft = panel.getBoundingClientRect().left;
    this.#host.setWidth(Math.round(Math.min(Math.max(event.clientX - panelLeft - 16, LIST_WIDTH_MIN), LIST_WIDTH_MAX)));
  };

  stop = (event: PointerEvent) => {
    if (this.#pointerId !== event.pointerId) return;
    this.#pointerId = null;
    if (this.#host.width() === this.#startWidth) return;
    this.#host.save(this.#startWidth);
  };

  cancel = (event: PointerEvent) => {
    if (this.#pointerId !== event.pointerId) return;
    this.#host.setWidth(this.#startWidth);
    this.#pointerId = null;
  };
}
