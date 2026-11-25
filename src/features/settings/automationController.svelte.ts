import type { AutomationSettings, ShellSettings } from '../../lib/settings';

export type AutomationFlag = keyof AutomationSettings;

/** What the automation switches need from the surrounding shell settings. */
export type AutomationSettingsHost = {
  readonly shellSettings: ShellSettings;
  readonly loaded: boolean;
  saveSection(merge: (current: ShellSettings) => ShellSettings): Promise<void>;
};

const OFF: AutomationSettings = { allowMutations: false, allowVoiceMutations: false };

/**
 * The two switches that let automation or voice change things. Turning one on is confirmed first;
 * turning one off saves at once. Each save changes only its own flag on freshly read settings.
 */
export class AutomationController {
  /** The switch whose confirmation is open. */
  confirming = $state<AutomationFlag | null>(null);
  error = $state('');
  origin = $state.raw<HTMLElement | null>(null);
  // Choices Rust has not confirmed yet.
  #pending = $state.raw<Partial<AutomationSettings>>({});
  readonly #host: AutomationSettingsHost;
  readonly flags: AutomationSettings = $derived.by(() => ({ ...OFF, ...this.#host.shellSettings.automation, ...this.#pending }));

  constructor(host: AutomationSettingsHost) {
    this.#host = host;
  }

  request = (flag: AutomationFlag, on: boolean, origin: HTMLElement | null) => {
    if (!this.#host.loaded || this.confirming || this.#pending[flag] !== undefined) return;
    this.error = '';
    if (!on) {
      void this.#save(flag, false);
      return;
    }
    this.origin = origin;
    this.confirming = flag;
  };

  cancel = () => {
    this.confirming = null;
  };

  confirm = () => {
    const flag = this.confirming;
    if (!flag) return;
    this.confirming = null;
    void this.#save(flag, true);
  };

  async #save(flag: AutomationFlag, on: boolean) {
    this.#pending = { ...this.#pending, [flag]: on };
    try {
      await this.#host.saveSection((current) => ({ ...current, automation: { ...OFF, ...current.automation, [flag]: on } }));
    } catch (error) {
      console.error('Failed to save automation settings', error);
      this.error = typeof error === 'string' ? error : error instanceof Error ? error.message : 'Automation settings could not be saved.';
    } finally {
      const rest = { ...this.#pending };
      delete rest[flag];
      this.#pending = rest;
    }
  }
}
