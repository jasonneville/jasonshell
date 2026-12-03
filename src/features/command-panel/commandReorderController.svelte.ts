import {
  captureQuickCommandOrder,
  moveQuickCommandById,
  sameQuickCommandOrder,
  type QuickCommandEntry
} from '../../lib/quickCommands';
import { cloneEntries, type SettingsSnapshot } from './commandEditor';

const DRAG_THRESHOLD_PX = 6;
const AUTOSCROLL_EDGE_PX = 36;
const CLICK_SUPPRESS_MS = 500;

type PointerDrag = {
  id: string;
  pointerId: number;
  startX: number;
  startY: number;
  original: QuickCommandEntry[];
  focusId: string | null;
  active: boolean;
  pointerY: number;
  targetIndex: number;
};

export type ReorderHost = {
  entries(): QuickCommandEntry[];
  setEntries(entries: QuickCommandEntry[]): void;
  listElement(): HTMLUListElement | null;
  structuralBusy(): boolean;
  currentSnapshot(): SettingsSnapshot;
  enqueue(desired: SettingsSnapshot, rollback: SettingsSnapshot, focusId: string | null): Promise<SettingsSnapshot>;
  focusEntry(id: string | null): void;
  selectCommand(entry: QuickCommandEntry): void;
  setPanelError(message: string): void;
  isDisposed(): boolean;
};

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** Saved-command ordering by pointer drag or Alt+arrow keys, with live-region announcements. */
export class CommandReorderController {
  draggingId = $state<string | null>(null);
  dropTargetId = $state<string | null>(null);
  liveMessage = $state('');

  #drag: PointerDrag | null = null;
  #suppressClickId: string | null = null;
  #autoScrollFrame: number | null = null;
  readonly #host: ReorderHost;

  constructor(host: ReorderHost) {
    this.#host = host;
  }

  /** True while a pointer press on a row may become (or is) a drag. */
  get hasPointerDrag(): boolean {
    return this.#drag !== null;
  }

  dispose() {
    this.#stopAutoScroll();
    this.#drag = null;
  }

  #announce(message: string) {
    this.liveMessage = message;
  }

  #commandPosition(id: string): number {
    const index = this.#host.entries().findIndex((entry) => entry.id === id);
    return index < 0 ? 0 : index + 1;
  }

  #rowsExcludingDragged(): HTMLElement[] {
    // Saved rows only: an unsaved "Untitled command" draft row (empty id) is never a drop target or position.
    return Array.from(this.#host.listElement()?.querySelectorAll<HTMLElement>('[data-command-id]') ?? [])
      .filter((row) => Boolean(row.dataset.commandId) && row.dataset.commandId !== this.#drag?.id);
  }

  #destinationIndexForPointer(clientY: number): number {
    return this.#rowsExcludingDragged().reduce((index, row) => {
      const rect = row.getBoundingClientRect();
      return index + (clientY > rect.top + rect.height / 2 ? 1 : 0);
    }, 0);
  }

  #autoScroll(clientY: number) {
    const list = this.#host.listElement();
    if (!list) return;
    const bounds = list.getBoundingClientRect();
    const edge = AUTOSCROLL_EDGE_PX;
    const step = clientY < bounds.top + edge
      ? -Math.max(2, Math.round((bounds.top + edge - clientY) / 5))
      : clientY > bounds.bottom - edge
        ? Math.max(2, Math.round((clientY - (bounds.bottom - edge)) / 5))
        : 0;
    if (step) list.scrollTop += step;
  }

  #scheduleAutoScroll() {
    if (this.#autoScrollFrame !== null) return;
    const tickAutoScroll = () => {
      this.#autoScrollFrame = null;
      const drag = this.#drag;
      if (!drag?.active) return;
      this.#autoScroll(drag.pointerY);
      this.#applyPointerPosition(drag.pointerY);
      this.#autoScrollFrame = window.requestAnimationFrame(tickAutoScroll);
    };
    this.#autoScrollFrame = window.requestAnimationFrame(tickAutoScroll);
  }

  #stopAutoScroll() {
    if (this.#autoScrollFrame !== null) window.cancelAnimationFrame(this.#autoScrollFrame);
    this.#autoScrollFrame = null;
  }

  #applyPointerPosition(clientY: number) {
    const drag = this.#drag;
    if (!drag?.active) return;
    const targetIndex = this.#destinationIndexForPointer(clientY);
    drag.targetIndex = targetIndex;
    const candidateRows = this.#rowsExcludingDragged();
    const targetId = candidateRows[Math.min(targetIndex, Math.max(candidateRows.length - 1, 0))]?.dataset.commandId ?? null;
    const moved = moveQuickCommandById(drag.original, drag.id, targetIndex);
    const position = moved.findIndex((entry) => entry.id === drag.id) + 1;
    this.#announce(`Moving ${moved.find((entry) => entry.id === drag.id)?.label ?? 'command'} to position ${position} of ${moved.length}.`);
    this.dropTargetId = targetId === drag.id ? null : targetId;
  }

  startPointerDrag = (event: PointerEvent, entry: QuickCommandEntry) => {
    const pointerTarget = event.target instanceof Element ? event.target : null;
    if (event.button !== 0 || this.#host.structuralBusy() || pointerTarget?.closest('.command-row-actions')) return;
    const target = event.currentTarget as HTMLElement;
    const entries = this.#host.entries();
    this.#drag = {
      id: entry.id,
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      original: cloneEntries(entries),
      focusId: entry.id,
      active: false,
      pointerY: event.clientY,
      targetIndex: entries.findIndex((current) => current.id === entry.id)
    };
    target.setPointerCapture(event.pointerId);
  };

  updatePointerDrag = (event: PointerEvent, entry: QuickCommandEntry) => {
    const drag = this.#drag;
    if (!drag || drag.id !== entry.id || drag.pointerId !== event.pointerId) return;
    drag.pointerY = event.clientY;
    if (!drag.active) {
      const distance = Math.hypot(event.clientX - drag.startX, event.clientY - drag.startY);
      if (distance < DRAG_THRESHOLD_PX) return;
      drag.active = true;
      this.draggingId = entry.id;
      event.preventDefault();
      this.#announce(`Grabbed ${entry.label}. Drag to reorder, then release.`);
      this.#scheduleAutoScroll();
    }
    event.preventDefault();
    this.#autoScroll(event.clientY);
    this.#applyPointerPosition(event.clientY);
  };

  finishPointerDrag = (event: PointerEvent, cancelled = false) => {
    const drag = this.#drag;
    if (!drag || drag.pointerId !== event.pointerId) return;
    const target = event.currentTarget instanceof HTMLElement ? event.currentTarget : null;
    this.#stopAutoScroll();
    if (drag.active) {
      event.preventDefault();
      this.#suppressNextClick(drag.id);
      if (cancelled) {
        this.#restoreEntries(drag.original);
        this.#announce(`Cancelled reorder for ${this.#host.entries().find((entry) => entry.id === drag.id)?.label ?? 'command'}.`);
      } else {
        const moved = moveQuickCommandById(drag.original, drag.id, drag.targetIndex);
        if (sameQuickCommandOrder(moved, captureQuickCommandOrder(drag.original))) {
          this.#announce('Command order unchanged.');
        } else {
          this.#host.setEntries(moved);
          this.#commit(drag.original, drag.focusId);
        }
      }
      this.#host.focusEntry(drag.focusId ?? drag.id);
    }
    this.#clearDrag();
    if (target?.hasPointerCapture(event.pointerId)) target.releasePointerCapture(event.pointerId);
  };

  cancelPointerDrag = (event: PointerEvent) => {
    this.finishPointerDrag(event, true);
  };

  #clearDrag() {
    this.#drag = null;
    this.draggingId = null;
    this.dropTargetId = null;
  }

  #commit(original: QuickCommandEntry[], focusId: string | null) {
    const rollback = { ...this.#host.currentSnapshot(), entries: cloneEntries(original) };
    const desired = this.#host.currentSnapshot();
    void this.#host.enqueue(desired, rollback, focusId).then(() => {
      if (!this.#host.isDisposed()) this.#announce('Command order saved.');
    }).catch((error) => {
      if (!this.#host.isDisposed()) {
        this.#host.setPanelError(`Quick command order could not be saved: ${errorText(error)}`);
        this.#announce('Command order save failed. Previous order restored.');
      }
    });
  }

  /** Alt+Arrow/Home/End moves the focused command; returns true when the key was a reorder gesture. */
  handleReorderKeydown = (event: KeyboardEvent, entry: QuickCommandEntry): boolean => {
    if (!event.altKey || this.#host.structuralBusy() || this.#drag) return false;
    const entries = this.#host.entries();
    const currentIndex = entries.findIndex((current) => current.id === entry.id);
    const targetIndex = event.key === 'ArrowUp' ? currentIndex - 1
      : event.key === 'ArrowDown' ? currentIndex + 1
      : event.key === 'Home' ? 0
      : event.key === 'End' ? entries.length - 1
      : currentIndex;
    if (!['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) return false;
    event.preventDefault();
    const original = cloneEntries(entries);
    const moved = moveQuickCommandById(entries, entry.id, Math.min(Math.max(targetIndex, 0), entries.length - 1));
    if (sameQuickCommandOrder(moved, captureQuickCommandOrder(entries))) {
      this.#announce(`${entry.label} is already at position ${this.#commandPosition(entry.id)} of ${entries.length}.`);
      this.#host.focusEntry(entry.id);
      return true;
    }
    this.#host.setEntries(moved);
    this.#announce(`${entry.label} moved to position ${this.#commandPosition(entry.id)} of ${this.#host.entries().length}. Saving.`);
    this.#commit(original, entry.id);
    this.#host.focusEntry(entry.id);
    return true;
  };

  handleRowClick = (event: MouseEvent, entry: QuickCommandEntry) => {
    if (event.target instanceof Element && event.target.closest('.command-row-actions')) return;
    if (this.#suppressClickId === entry.id) {
      event.preventDefault();
      event.stopPropagation();
      this.#suppressClickId = null;
      return;
    }
    if (event.target instanceof Element && event.target.closest('.command-select, .command-context-trigger, .command-rename')) return;
    this.#host.selectCommand(entry);
  };

  #suppressNextClick(id: string) {
    this.#suppressClickId = id;
    window.setTimeout(() => { if (this.#suppressClickId === id) this.#suppressClickId = null; }, CLICK_SUPPRESS_MS);
  }

  #restoreEntries(original: readonly QuickCommandEntry[]) {
    const entries = this.#host.entries();
    const liveEntriesById = new Map(entries.map((entry) => [entry.id, entry]));
    const originalIds = new Set(original.map((entry) => entry.id));
    const restored = original
      .map((entry) => liveEntriesById.get(entry.id))
      .filter((entry): entry is QuickCommandEntry => entry !== undefined);
    this.#host.setEntries([...restored, ...entries.filter((entry) => !originalIds.has(entry.id))]);
  }

  /** Abort an in-flight pointer drag, restoring the original order. Returns whether one was pending. */
  cancelActivePointerReorder = (restoreFocus = true): boolean => {
    const drag = this.#drag;
    if (!drag) return false;
    this.#stopAutoScroll();
    const row = this.#host.listElement()?.querySelector<HTMLElement>(`[data-command-id="${CSS.escape(drag.id)}"]`);
    if (drag.active) {
      this.#restoreEntries(drag.original);
      this.#suppressNextClick(drag.id);
      this.#announce('Reorder cancelled. Previous order restored.');
      if (restoreFocus) this.#host.focusEntry(drag.focusId ?? drag.id);
    }
    this.#clearDrag();
    if (row?.hasPointerCapture(drag.pointerId)) row.releasePointerCapture(drag.pointerId);
    return true;
  };

  /** Any other command action first cancels a pending drag without moving focus. */
  cancelForAction = (): boolean => this.cancelActivePointerReorder(false);
}
