import { tick } from 'svelte';
import type { QuickCommandEntry } from '../../lib/quickCommands';

const CONTEXT_MENU_WIDTH = 172;
const CONTEXT_MENU_HEIGHT = 92;

export type ContextMenuHost = {
  panelElement(): HTMLElement | undefined;
  listElement(): HTMLElement | null;
  entries(): readonly QuickCommandEntry[];
  /** The command the narrow layout's More actions acts on (null for a new draft). */
  moreTarget(): QuickCommandEntry | null;
  cancelForAction(): void;
  cancelActivePointerReorder(): boolean;
  startRename(entry: QuickCommandEntry, inPicker: boolean): void;
  requestDelete(id: string, returnFocusTo: HTMLButtonElement | null): void;
  showHistory(entry: QuickCommandEntry): void;
  edit(entry: QuickCommandEntry): void;
  duplicate(entry: QuickCommandEntry): void;
};

/** The row context menu and the narrow layout's More actions menu, and the actions (rename included) they start. */
export class CommandContextMenuController {
  entry = $state.raw<QuickCommandEntry | null>(null);
  /** Which menu `entry` opened: the row's context menu, or the narrow layout's More actions menu. */
  kind = $state<'row' | 'more'>('row');
  position = $state.raw({ x: 16, y: 112 });
  element = $state<HTMLDivElement>();
  firstAction = $state<HTMLButtonElement>();

  readonly #host: ContextMenuHost;

  constructor(host: ContextMenuHost) {
    this.#host = host;
  }

  close() {
    this.entry = null;
  }

  #place(entry: QuickCommandEntry, x: number, y: number) {
    const panelBounds = this.#host.panelElement()!.getBoundingClientRect();
    this.position = {
      x: Math.max(8, Math.min(x - panelBounds.left, panelBounds.width - CONTEXT_MENU_WIDTH)),
      y: Math.max(8, Math.min(y - panelBounds.top, panelBounds.height - CONTEXT_MENU_HEIGHT))
    };
    this.entry = entry;
    void tick().then(() => this.firstAction?.focus());
  }

  openContextMenu = (event: MouseEvent, entry: QuickCommandEntry) => {
    event.preventDefault();
    this.#host.cancelForAction();
    this.kind = 'row';
    this.#place(entry, event.clientX, event.clientY);
  };

  moreButton(): HTMLButtonElement | null {
    return this.#host.panelElement()?.querySelector<HTMLButtonElement>('.command-more-button') ?? null;
  }

  /** Narrow layout: Rename / Duplicate / Delete for the selected command, opened from the button beside the Select. */
  openMoreMenu = (event: MouseEvent) => {
    event.stopPropagation();
    const entry = this.#host.moreTarget();
    if (!entry) return;
    this.#host.cancelForAction();
    if (this.entry && this.kind === 'more') { this.entry = null; return; }
    this.kind = 'more';
    const bounds = (event.currentTarget as HTMLElement).getBoundingClientRect();
    this.#place(entry, bounds.right - CONTEXT_MENU_WIDTH, bounds.bottom);
  };

  openKeyboardContextMenu = (event: KeyboardEvent, entry: QuickCommandEntry) => {
    if (event.key !== 'ContextMenu' && !(event.key === 'F10' && event.shiftKey)) return;
    event.preventDefault();
    this.#host.cancelForAction();
    this.kind = 'row';
    const bounds = (event.currentTarget as HTMLElement).getBoundingClientRect();
    this.#place(entry, bounds.left, bounds.bottom);
  };

  renameEntry = () => {
    if (this.entry) this.#host.startRename(this.entry, this.kind === 'more');
  };

  deleteEntry = () => {
    if (this.entry) this.#host.requestDelete(this.entry.id, this.kind === 'more' ? this.moreButton() : null);
  };

  showHistory = () => {
    const entry = this.entry;
    if (!entry) return;
    this.entry = null;
    this.#host.showHistory(entry);
  };

  editEntry = () => {
    const entry = this.entry;
    if (!entry) return;
    this.entry = null;
    this.#host.edit(entry);
  };

  duplicateEntry = () => {
    if (this.entry) this.#host.duplicate(this.entry);
  };

  dismiss = (event: MouseEvent) => {
    if (this.element?.contains(event.target as Node)) return;
    this.entry = null;
  };

  /** Escape: end a pointer reorder, else close an open menu and focus its owner. True when it consumed the key. */
  dismissOnEscape(event: KeyboardEvent): boolean {
    if (this.#host.cancelActivePointerReorder()) { event.preventDefault(); return true; }
    if (!this.entry) return false;
    event.preventDefault();
    const id = this.entry.id;
    this.entry = null;
    if (!this.#host.entries().some((entry) => entry.id === id)) return true;
    const owner = this.kind === 'more'
      ? this.moreButton()
      : this.#host.listElement()?.querySelector<HTMLButtonElement>(`[data-command-id="${CSS.escape(id)}"] .command-select`);
    if (owner?.isConnected && !owner.disabled) owner.focus({ preventScroll: true });
    return true;
  }
}
