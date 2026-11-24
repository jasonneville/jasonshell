import {
  addShellPreferencesChangeListener,
  defaultShellPreferences,
  formatShellDate,
  formatShellTime,
  getInitialShellPreferences,
  normalizeShellPreferences,
  overlayPendingShellPreferences,
  installGoogleFontPreference,
  patchShellPreferences,
  setShellPreferences,
  shellFontOptions,
  type ShellPreferences
} from '../../lib/shellPreferences';
import {
  defaultShellSettings,
  loadShellSettings,
  saveShellBarLock,
  saveShellSettings,
  type ShellSettings
} from '../../lib/settings';
import { DEFAULT_SEARCH_SETTINGS, WEB_SEARCH_ENGINES, type WebSearchEngine } from '../../lib/searchSettings';
import { normalizeStackTerminalProfile, type StackTerminalProfile } from '../../lib/stackPopup';

export type ShellSettingsApi = {
  load: typeof loadShellSettings;
  save: typeof saveShellSettings;
  saveBarLock: typeof saveShellBarLock;
};

const defaultApi: ShellSettingsApi = { load: loadShellSettings, save: saveShellSettings, saveBarLock: saveShellBarLock };

function errorMessage(error: unknown, fallback: string): string {
  return error instanceof Error ? error.message : fallback;
}

/**
 * Appearance/clock preferences plus the JSON shell settings (terminal profile, web engine, bar
 * locks). Hotkeys live in their own controller; this one only preserves them across saves.
 */
export class ShellSettingsController {
  preferences = $state.raw<ShellPreferences>(getInitialShellPreferences());
  shellSettings = $state.raw<ShellSettings>(defaultShellSettings());
  selectedStackTerminalProfile = $state<StackTerminalProfile>('windowsTerminal');
  selectedWebEngine = $state<WebSearchEngine>(DEFAULT_SEARCH_SETTINGS.search.webEngine);
  loaded = $state(false);
  settingsError = $state('');
  googleFontLink = $state('');
  googleFontStatus = $state('');
  googleFontError = $state('');

  readonly fontSelectOptions = $derived(
    shellFontOptions(this.preferences.customFonts).map((font) => ({ value: font.id, label: font.label }))
  );
  // The preview clock is a snapshot taken when Settings opens, as before.
  readonly #now = new Date();
  readonly datePreview = $derived(formatShellDate(this.#now, this.preferences.dateFormat));
  readonly timePreview = $derived(formatShellTime(this.#now, this.preferences));

  #mounted = false;
  #selectSaves: Promise<void> = Promise.resolve();
  readonly #api: ShellSettingsApi;
  readonly #onLoaded: (settings: ShellSettings) => void;

  constructor(options: { api?: Partial<ShellSettingsApi>; onLoaded?: (settings: ShellSettings) => void } = {}) {
    this.#api = { ...defaultApi, ...options.api };
    this.#onLoaded = options.onLoaded ?? (() => undefined);
  }

  /** Load settings; returns the disposer. */
  mount(): () => void {
    this.#mounted = true;
    void this.#load();
    // Preferences saved anywhere (this panel included) arrive as one accepted change.
    const stopPreferences = addShellPreferencesChangeListener((preferences) => {
      this.preferences = this.#withUnconfirmed(preferences);
    });
    return () => {
      this.#mounted = false;
      this.flushPreferences();
      stopPreferences();
    };
  }

  /** Accept settings saved elsewhere (hotkey save) as the new truth. */
  replaceSettings(settings: ShellSettings) {
    this.shellSettings = settings;
  }

  async #load() {
    try {
      const settings = await this.#api.load();
      if (!this.#mounted) return;
      this.shellSettings = settings;
      this.#onLoaded(settings);
      this.selectedStackTerminalProfile = normalizeStackTerminalProfile(settings.stackBrowser?.terminalProfile);
      this.selectedWebEngine = settings.search?.webEngine ?? DEFAULT_SEARCH_SETTINGS.search.webEngine;
      this.loaded = true;
      this.settingsError = '';
    } catch (error) {
      console.error('Failed to load shell settings', error);
      this.selectedStackTerminalProfile = 'windowsTerminal';
      this.selectedWebEngine = DEFAULT_SEARCH_SETTINGS.search.webEngine;
      this.loaded = false;
      this.settingsError = errorMessage(error, 'Shell settings unavailable.');
    }
  }

  /** Date-format text typed but not yet sent (debounced); shown immediately, saved shortly after. */
  #typedDateFormat: string | null = null;
  #dateFormatTimer: ReturnType<typeof setTimeout> | null = null;

  /** An accepted snapshot never overwrites what the user already changed but Rust has not confirmed. */
  #withUnconfirmed(preferences: ShellPreferences): ShellPreferences {
    const merged = overlayPendingShellPreferences(preferences);
    return this.#typedDateFormat === null ? merged : normalizeShellPreferences({ ...merged, dateFormat: this.#typedDateFormat });
  }

  /** Optimistic: show the change now, save it through the preference lane, restore Rust's value on failure. */
  #persistPatch(next: ShellPreferences, save: () => Promise<ShellPreferences>) {
    this.preferences = next;
    save().then((saved) => {
      // A newer, still-pending edit supersedes this result.
      this.preferences = this.#withUnconfirmed(saved);
      this.settingsError = '';
    }).catch((error) => {
      console.error('Failed to save UI preferences', error);
      this.preferences = this.#withUnconfirmed(getInitialShellPreferences());
      this.settingsError = errorMessage(error, 'Preferences could not be saved.');
    });
  }

  updatePreferences = (patch: Partial<ShellPreferences>) => {
    this.#persistPatch(normalizeShellPreferences({ ...this.preferences, ...patch }), () => patchShellPreferences(patch));
  };

  /** Send a debounced date-format edit now (blur, closing Settings, unmount). */
  flushPreferences = () => {
    if (this.#dateFormatTimer !== null) clearTimeout(this.#dateFormatTimer);
    this.#dateFormatTimer = null;
    const typed = this.#typedDateFormat;
    if (typed === null) return;
    this.#typedDateFormat = null;
    this.updatePreferences({ dateFormat: typed });
  };

  updateShellBarLock = (edge: 'top' | 'bottom', locked: boolean) => {
    this.shellSettings = {
      ...this.shellSettings,
      ui: {
        ...this.shellSettings.ui,
        ...(edge === 'top' ? { lockTopBarHeight: locked } : { lockBottomBarHeight: locked })
      }
    };
    void this.#api.saveBarLock(edge, locked)
      .then((settings) => {
        if (this.#mounted) this.shellSettings = { ...settings, hotkeys: this.shellSettings.hotkeys };
      })
      .catch((error) => {
        console.error('Failed to save shell bar lock setting', error);
      });
  };

  handleFontChange = (value: string) => {
    this.updatePreferences({ fontId: value as ShellPreferences['fontId'] });
    this.googleFontStatus = '';
    this.googleFontError = '';
  };

  handleStackEditorFontChange = (value: string) => {
    this.updatePreferences({ stackEditorFontId: value as ShellPreferences['stackEditorFontId'] });
  };

  handleGoogleFontLinkInput = (event: Event) => {
    const target = event.currentTarget instanceof HTMLInputElement ? event.currentTarget : null;
    this.googleFontLink = target?.value ?? '';
    this.googleFontStatus = '';
    this.googleFontError = '';
  };

  installGoogleFont = () => {
    try {
      const link = this.googleFontLink;
      const pending = installGoogleFontPreference(link, this.preferences);
      this.googleFontLink = '';
      pending.then((saved) => {
        this.preferences = this.#withUnconfirmed(saved);
        const selected = shellFontOptions(saved.customFonts).find((font) => font.id === saved.fontId);
        this.googleFontStatus = selected ? `Installed and applied ${selected.label}.` : 'Installed and applied font.';
        this.googleFontError = '';
      }).catch((error) => {
        this.googleFontStatus = '';
        this.googleFontError = errorMessage(error, 'The font could not be saved.');
      });
    } catch (error) {
      this.googleFontStatus = '';
      this.googleFontError = errorMessage(error, 'Paste a valid https://fonts.google.com font link.');
    }
  };

  handleDateFormatInput = (event: Event) => {
    const target = event.currentTarget instanceof HTMLInputElement ? event.currentTarget : null;
    // Typing: show it at once, but save once the user pauses (flushed on blur and close).
    this.#typedDateFormat = target?.value ?? '';
    this.preferences = normalizeShellPreferences({ ...this.preferences, dateFormat: this.#typedDateFormat });
    if (this.#dateFormatTimer !== null) clearTimeout(this.#dateFormatTimer);
    this.#dateFormatTimer = setTimeout(this.flushPreferences, 400);
  };

  handleWebEngineChange = async (value: string) => {
    const engine = WEB_SEARCH_ENGINES.find((candidate) => candidate === value);
    if (!this.loaded || !engine) return;

    this.selectedWebEngine = engine;
    try {
      const saved = await this.#saveSelectSettings();
      if (!this.#mounted) return;
      this.shellSettings = { ...saved, hotkeys: this.shellSettings.hotkeys };
      this.settingsError = '';
    } catch (error) {
      console.error('Failed to save web search engine', error);
      this.settingsError = errorMessage(error, 'Web search engine unavailable.');
    }
  };

  handleStackTerminalProfileChange = async (value: string) => {
    if (!this.loaded) return;

    this.selectedStackTerminalProfile = normalizeStackTerminalProfile(value);
    try {
      const saved = await this.#saveSelectSettings();
      if (!this.#mounted) return;
      this.shellSettings = { ...saved, hotkeys: this.shellSettings.hotkeys };
      this.settingsError = '';
    } catch (error) {
      console.error('Failed to save Stack Browser terminal profile', error);
      this.settingsError = errorMessage(error, 'Terminal profile unavailable.');
    }
  };

  // Selects save one at a time, each onto settings read just before it: bar
  // height, locks, and hotkeys changed elsewhere meanwhile must survive.
  #saveSelectSettings(): Promise<ShellSettings> {
    const save = this.#selectSaves.then(async () => {
      const current = await this.#api.load();
      return this.#api.save({
        ...current,
        stackBrowser: { ...current.stackBrowser, terminalProfile: this.selectedStackTerminalProfile },
        search: { ...current.search, webEngine: this.selectedWebEngine }
      });
    });
    this.#selectSaves = save.then(() => undefined, () => undefined);
    return save;
  }

  /** The "Reset" footer button: presentation preferences only (the theme resets separately). */
  resetPresentation() {
    const defaults = {
      fontId: defaultShellPreferences.fontId,
      stackEditorFontId: 'google-sans-code',
      customFonts: this.preferences.customFonts,
      dateFormat: 'EEE, MMM d',
      use24HourTime: false,
      showSeconds: true,
      compactDensity: false,
      strongFocusRing: false,
      reducedTransparency: false,
      showSearchShortcutHint: true
    };
    this.#typedDateFormat = null;
    this.#persistPatch(normalizeShellPreferences(defaults), () => setShellPreferences(defaults));
  }
}
