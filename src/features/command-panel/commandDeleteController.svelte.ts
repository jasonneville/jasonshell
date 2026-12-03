import { tick } from 'svelte';
import { readQuickCommandHistory, type QuickCommandEntry } from '../../lib/quickCommands';

export type DeleteHost = {
  isDisposed(): boolean;
  entries(): readonly QuickCommandEntry[];
  cancelForAction(): void;
  structuralPending(): boolean;
  closeMenu(): void;
  panelElement(): HTMLElement | undefined;
  /** Remove the command and save; rejects when the save fails. */
  removeEntry(id: string): Promise<void>;
  setPanelError(message: string): void;
  clearFormErrors(): void;
};

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** "Confirm Delete": the alertdialog, its focus trap, the running-command guard, and focus back to what opened it. */
export class CommandDeleteController {
  deleteConfirmation = $state.raw<QuickCommandEntry | null>(null);
  busy = $state(false);
  dialogElement = $state<HTMLDivElement | null>(null);

  #trigger: HTMLButtonElement | null = null;
  readonly #host: DeleteHost;

  constructor(host: DeleteHost) {
    this.#host = host;
  }

  deleteEntry = async (id: string, event?: MouseEvent, returnFocusTo?: HTMLButtonElement | null) => {
    if (this.#host.isDisposed()) return;
    this.#host.cancelForAction();
    if (this.#host.structuralPending()) return;
    const entry = this.#host.entries().find((current) => current.id === id);
    if (!entry || this.busy) return;
    const trigger = event?.currentTarget;
    this.#trigger = returnFocusTo ?? (trigger instanceof HTMLButtonElement ? trigger : null);
    this.deleteConfirmation = entry;
    this.#host.closeMenu();
    await this.#focusDeleteConfirmation();
  };

  #buttons(): HTMLButtonElement[] {
    return Array.from(this.dialogElement?.querySelectorAll('button') ?? []) as HTMLButtonElement[];
  }

  async #focusDeleteConfirmation() {
    if (this.#host.isDisposed()) return;
    await tick();
    if (this.#host.isDisposed() || !this.deleteConfirmation || this.busy) return;
    this.#buttons()[0]?.focus();
  }

  async #restoreDeleteTriggerFocus() {
    if (this.#host.isDisposed()) return;
    const trigger = this.#trigger;
    this.#trigger = null;
    await tick();
    if (this.#host.isDisposed()) return;
    if (trigger?.isConnected) trigger.focus();
    else this.#host.panelElement()?.focus();
  }

  #focusButton(direction: 1 | -1) {
    const buttons = this.#buttons().filter((button) => !button.disabled);
    if (!buttons.length) { this.dialogElement?.focus(); return; }
    const activeButton = document.activeElement instanceof HTMLButtonElement ? document.activeElement : null;
    const currentIndex = activeButton ? buttons.indexOf(activeButton) : -1;
    const nextIndex = currentIndex < 0 ? (direction > 0 ? 0 : buttons.length - 1) : (currentIndex + direction + buttons.length) % buttons.length;
    buttons[nextIndex]?.focus();
  }

  confirm = async () => {
    if (this.#host.isDisposed()) return;
    this.#host.cancelForAction();
    if (!this.deleteConfirmation || this.busy || this.#host.structuralPending()) return;
    const id = this.deleteConfirmation.id;
    this.busy = true;
    this.#host.clearFormErrors();
    this.#host.setPanelError('');
    try {
      const latestRuns = await readQuickCommandHistory({ id });
      if (this.#host.isDisposed()) return;
      if (latestRuns.some((run) => run.running)) { this.#host.setPanelError('Cannot delete quick command while it is running.'); return; }
      await this.#host.removeEntry(id);
      if (this.#host.isDisposed()) return;
      this.deleteConfirmation = null;
      await this.#restoreDeleteTriggerFocus();
    } catch (error) {
      if (this.#host.isDisposed()) return;
      this.#host.setPanelError(errorText(error));
      this.deleteConfirmation = null;
      await this.#restoreDeleteTriggerFocus();
    } finally {
      if (!this.#host.isDisposed()) this.busy = false;
    }
  };

  cancel = () => {
    if (this.busy) return;
    this.deleteConfirmation = null;
    void this.#restoreDeleteTriggerFocus();
  };

  handleKeydown = (event: KeyboardEvent) => {
    if (event.key === 'Escape') { event.preventDefault(); this.cancel(); return; }
    if (event.key !== 'Tab') return;
    event.preventDefault();
    if (this.busy) { this.dialogElement?.focus(); return; }
    this.#focusButton(event.shiftKey ? -1 : 1);
  };
}
