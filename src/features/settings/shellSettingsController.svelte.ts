import {
  addShellPreferencesChangeListener,
  defaultShellPreferences,
  formatShellDate,
  formatShellTime,
  getInitialShellPreferences,
  normalizeShellPreferences,
  overlayPendingShellPreferences,
  injectCustomFontStylesheets,
  installGoogleFontPreference,
  installSavedCustomFonts,
  patchShellPreferences,
  refreshCustomFontStylesheet,
  setShellPreferences,
  shellFontOptions,
  type ShellPreferences
} from '../../lib/shellPreferences';
import { stateFeed } from '../../lib/stateFeed.svelte';
import { uiState } from '../../lib/uiState';
import {
  defaultShellSettings,
  saveShellBarLock,
  saveShellSettings,
  type ShellSettings
} from '../../lib/settings';
import { DEFAULT_SEARCH_SETTINGS, WEB_SEARCH_ENGINES, type WebSearchEngine } from '../../lib/searchSettings';
import { previewCompletionSound } from '../../lib/completionSoundPreview';
import {
  normalizeQuickCommandCompletionSound,
  QUICK_COMMAND_COMPLETION_SOUNDS,
  type QuickCommandCompletionSound
} from '../../lib/quickCommands';
import { normalizeStackTerminalProfile, type StackTerminalProfile } from '../../lib/stackPopup';

export type ShellSettingsApi = {
  save: typeof saveShellSettings;
  saveBarLock: typeof saveShellBarLock;
};

type SearchSettings = ShellSettings['search'];
type SearchPatch = (search: SearchSettings) => SearchSettings;

const defaultApi: ShellSettingsApi = { save: saveShellSettings, saveBarLock: saveShellBarLock };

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
  selectedCompletionSound = $state<QuickCommandCompletionSound>('droplet');
  completionSoundPreviewError = $state('');
  loaded = $state(false);
  settingsError = $state('');
  searchError = $state('');
  // Switches already flipped here whose save Rust has not confirmed yet.
  #searchPatches = $state.raw<SearchPatch[]>([]);
  readonly search = $derived(this.#searchPatches.reduce((search, patch) => patch(search), { ...this.shellSettings.search }));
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
  /** The Rust `settings` feed (this window's projection: custom shortcut targets included, no Quick Commands). */
  readonly #feed = stateFeed('settings');
  #selectSaves: Promise<void> = Promise.resolve();
  readonly #api: ShellSettingsApi;
  readonly #onLoaded: (settings: ShellSettings) => void;

  constructor(options: { api?: Partial<ShellSettingsApi>; onLoaded?: (settings: ShellSettings) => void } = {}) {
    this.#api = { ...defaultApi, ...options.api };
    this.#onLoaded = options.onLoaded ?? (() => undefined);
  }

  /** Follow the settings feed (its first frame is the load); returns the disposer. */
  mount(): () => void {
    this.#mounted = true;
    const stopSnapshots = this.#feed.onSnapshot((settings) => this.#onSnapshot(settings));
    const releaseFeed = this.#feed.start();
    // A feed that ends before it ever delivered is a failed load.
    const stopWatching = $effect.root(() => {
      $effect(() => {
        if (this.#feed.value !== undefined) return;
        if (this.#feed.error === null && this.#feed.status !== 'error' && this.#feed.status !== 'closed') return;
        this.loaded = false;
        this.settingsError = 'Shell settings unavailable.';
      });
    });
    // Preferences saved anywhere (this panel included) arrive as one accepted change.
    const stopPreferences = addShellPreferencesChangeListener((preferences) => {
      this.preferences = this.#withUnconfirmed(preferences);
      this.#installSavedFontsOnce(preferences);
    });
    // Rust-confirmed preferences already known: install their custom fonts now (otherwise the first accepted change does).
    const confirmed = uiState().section('preferences')?.value;
    if (confirmed != null) this.#installSavedFontsOnce(normalizeShellPreferences(confirmed));
    return () => {
      this.#mounted = false;
      this.flushPreferences();
      stopPreferences();
      stopWatching();
      stopSnapshots();
      releaseFeed();
    };
  }

  #savedFontsHandled = false;

  /**
   * Fonts are stored locally by Rust: make sure every saved custom font is there (best effort, once per Settings
   * session, no retry loop). A failure shows in the font error line and keeps the preference.
   */
  #installSavedFontsOnce(preferences: ShellPreferences) {
    if (this.#savedFontsHandled) return;
    this.#savedFontsHandled = true;
    if (preferences.customFonts.length === 0) return;
    void installSavedCustomFonts(preferences.customFonts, undefined, (error) => {
      if (!this.#mounted) return;
      this.googleFontStatus = '';
      this.googleFontError = errorMessage(error, 'A saved font could not be installed.');
    }, (font) => {
      // The files exist now: a link that already failed to load (font saved before local storage) reloads at once.
      refreshCustomFontStylesheet(font.cssUrl);
    });
  }

  /** Accept settings saved elsewhere (hotkey save) as the new truth. */
  replaceSettings(settings: ShellSettings) {
    this.shellSettings = settings;
  }

  /** Shortcuts change only through their own Save; every other answer keeps the ones shown. */
  #acceptSaved(saved: ShellSettings) {
    const { hotkeys, customHotkeys } = this.shellSettings;
    this.shellSettings = { ...saved, hotkeys, customHotkeys };
  }

  /**
   * The first frame is the load: it seeds everything, selections included. Later frames (a save here or in another
   * window, a hotkey or bar change) are accepted like a save answer: the shortcuts and the selections shown stay.
   */
  #onSnapshot(settings: ShellSettings) {
    if (!this.#mounted) return;
    if (this.loaded) {
      this.#acceptSaved(settings);
      return;
    }
    this.shellSettings = settings;
    this.#onLoaded(settings);
    this.selectedStackTerminalProfile = normalizeStackTerminalProfile(settings.stackBrowser?.terminalProfile);
    this.selectedWebEngine = settings.search?.webEngine ?? DEFAULT_SEARCH_SETTINGS.search.webEngine;
    this.selectedCompletionSound = normalizeQuickCommandCompletionSound(settings.quickCommands?.completionSound);
    this.loaded = true;
    this.settingsError = '';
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
        if (this.#mounted) this.#acceptSaved(settings);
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
    // A font installed by hand makes the mount-time pass moot.
    this.#savedFontsHandled = true;
    try {
      const link = this.googleFontLink;
      const pending = installGoogleFontPreference(link, this.preferences);
      this.googleFontLink = '';
      pending.then((saved) => {
        this.preferences = this.#withUnconfirmed(saved);
        // The font is on disk and saved: add its local stylesheet now (the saving window applies it at once).
        injectCustomFontStylesheets(saved.customFonts);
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
      this.#acceptSaved(saved);
      this.settingsError = '';
    } catch (error) {
      console.error('Failed to save web search engine', error);
      this.settingsError = errorMessage(error, 'Web search engine unavailable.');
    }
  };

  handleCompletionSoundChange = async (value: string) => {
    const sound = QUICK_COMMAND_COMPLETION_SOUNDS.find((candidate) => candidate === value);
    if (!this.loaded || !sound) return;

    this.selectedCompletionSound = sound;
    try {
      const saved = await this.#saveOntoFreshSettings((current) => ({
        ...current,
        quickCommands: { ...current.quickCommands, completionSound: sound }
      }));
      if (!this.#mounted) return;
      this.#acceptSaved(saved);
      this.settingsError = '';
    } catch (error) {
      console.error('Failed to save completion sound', error);
      this.settingsError = errorMessage(error, 'Completion sound unavailable.');
    }
  };

  /** Plays the selected sound without saving. A failure is shown beside the control and never blocks it. */
  previewCompletionSound = async () => {
    try {
      await previewCompletionSound(this.selectedCompletionSound);
      if (this.#mounted) this.completionSoundPreviewError = '';
    } catch (error) {
      if (this.#mounted) this.completionSoundPreviewError = errorMessage(error, 'Preview unavailable.');
    }
  };

  handleStackTerminalProfileChange = async (value: string) => {
    if (!this.loaded) return;

    this.selectedStackTerminalProfile = normalizeStackTerminalProfile(value);
    try {
      const saved = await this.#saveSelectSettings();
      if (!this.#mounted) return;
      this.#acceptSaved(saved);
      this.settingsError = '';
    } catch (error) {
      console.error('Failed to save Stack Browser terminal profile', error);
      this.settingsError = errorMessage(error, 'Terminal profile unavailable.');
    }
  };

  setClipboardHistory = (clipboardHistory: boolean) => {
    void this.#saveSearchPatch((search) => ({ ...search, clipboardHistory }));
  };

  setPluginEnabled = (id: string, enabled: boolean) => {
    void this.#saveSearchPatch((search) => {
      const others = (search.enabledPlugins ?? []).filter((candidate) => candidate !== id);
      return { ...search, enabledPlugins: enabled ? [...others, id] : others };
    });
  };

  /** Optimistic: the switch moves now and moves back if the save fails. */
  async #saveSearchPatch(patch: SearchPatch) {
    if (!this.loaded) return;
    this.#searchPatches = [...this.#searchPatches, patch];
    try {
      const saved = await this.#saveOntoFreshSettings((current) => ({ ...current, search: patch({ ...current.search }) }));
      if (!this.#mounted) return;
      this.#acceptSaved(saved);
      this.searchError = '';
    } catch (error) {
      console.error('Failed to save search settings', error);
      this.searchError = errorMessage(error, 'Search settings could not be saved.');
    } finally {
      this.#searchPatches = this.#searchPatches.filter((pending) => pending !== patch);
    }
  }

  #saveSelectSettings(): Promise<ShellSettings> {
    return this.#saveOntoFreshSettings((current) => ({
      ...current,
      stackBrowser: { ...current.stackBrowser, terminalProfile: this.selectedStackTerminalProfile },
      search: { ...current.search, webEngine: this.selectedWebEngine }
    }));
  }

  /** Save one section onto fresh settings and accept the answer; rejects when the save fails. */
  async saveSection(merge: (current: ShellSettings) => ShellSettings) {
    const saved = await this.#saveOntoFreshSettings(merge);
    if (this.#mounted) this.#acceptSaved(saved);
  }

  // Saves run one at a time, each onto settings read just before it: bar
  // height, locks, and hotkeys changed elsewhere meanwhile must survive. "Read just before" is a fresh
  // subscription (its first frame is Rust's committed state); a held feed value could lag a frame in flight.
  #saveOntoFreshSettings(merge: (current: ShellSettings) => ShellSettings): Promise<ShellSettings> {
    const save = this.#selectSaves.then(async () => this.#api.save(merge(await this.#feed.refresh())));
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
      backdrop: defaultShellPreferences.backdrop,
      showSearchShortcutHint: true,
      // Accessibility, not presentation: Reset keeps the user's screen-reader choice.
      terminalScreenReaderMode: this.preferences.terminalScreenReaderMode,
      // Not presentation either: setShellPreferences keeps the stored tour completion, so the local copy does too.
      onboarding: this.preferences.onboarding
    };
    this.#typedDateFormat = null;
    this.#persistPatch(normalizeShellPreferences(defaults), () => setShellPreferences(defaults));
  }
}
