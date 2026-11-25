import { tick } from 'svelte';
import { invoke } from '../../ipc/invoke.js';
import { IPC_COMMANDS } from '../../ipc/commands.js';
import { triggerSystemPowerAction, type SystemPowerAction } from '../../lib/settingsPanel';

export const POWER_ACTION_LABELS: Record<SystemPowerAction, string> = {
  sleep: 'Sleep',
  restart: 'Restart',
  shutdown: 'Turn Off'
};

/** Confirm-then-run system power actions. */
export class PowerController {
  pending = $state<SystemPowerAction | null>(null);
  error = $state('');
  busy = $state(false);

  readonly #trigger: typeof triggerSystemPowerAction;

  constructor(trigger: typeof triggerSystemPowerAction = triggerSystemPowerAction) {
    this.#trigger = trigger;
  }

  request = (action: SystemPowerAction) => {
    this.pending = action;
    this.error = '';
  };

  cancel = () => {
    if (this.busy) return;
    this.pending = null;
    this.error = '';
  };

  confirm = async () => {
    if (!this.pending || this.busy) return;
    this.busy = true;
    this.error = '';
    try {
      await this.#trigger({ action: this.pending });
      this.pending = null;
    } catch (error) {
      this.error = error instanceof Error ? error.message : 'Power action failed.';
    } finally {
      this.busy = false;
    }
  };
}

/**
 * What the exit flow needs from the theme editor (which may hold an unsaved selection prompt).
 * Holds are counted: every `true` from `deferSelectionPrompt` is one hold, released once.
 */
export type ExitThemeHost = {
  deferSelectionPrompt(): boolean;
  resumeSelectionPrompt(): void;
};

/** Confirm-then-request JasonShell exit, restoring focus to the opener when cancelled. */
export class ExitController {
  confirming = $state(false);
  exiting = $state(false);
  error = $state('');
  origin = $state.raw<HTMLElement | null>(null);

  #held: ExitThemeHost | undefined;
  readonly #theme: () => ExitThemeHost | undefined;
  readonly #requestExit: () => Promise<void>;

  constructor(
    theme: () => ExitThemeHost | undefined,
    requestExit: () => Promise<void> = () => invoke<void>(IPC_COMMANDS.requestShellExit)
  ) {
    this.#theme = theme;
    this.#requestExit = requestExit;
  }

  open = (event: MouseEvent) => {
    if (this.exiting || this.confirming) return;
    // A cancel that is still restoring focus keeps its hold; reopening reuses it.
    if (!this.#held) {
      const theme = this.#theme();
      if (theme && !theme.deferSelectionPrompt()) return;
      this.#held = theme;
    }
    this.origin = event.currentTarget instanceof HTMLElement ? event.currentTarget : null;
    this.error = '';
    this.confirming = true;
  };

  async #restoreFocus() {
    await tick();
    if (this.confirming || this.exiting) return;
    this.origin?.focus();
    const held = this.#held;
    this.#held = undefined;
    held?.resumeSelectionPrompt();
  }

  cancel = () => {
    this.confirming = false;
    void this.#restoreFocus();
  };

  confirm = async () => {
    if (!this.confirming || this.exiting) return;
    this.exiting = true;
    this.confirming = false;
    try {
      await this.#requestExit();
    } catch {
      this.exiting = false;
      this.error = 'Could not request JasonShell exit.';
      await this.#restoreFocus();
    }
  };
}
