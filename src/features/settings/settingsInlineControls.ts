// Inline adapters for Settings search results (contract §2). Each key in SETTINGS_INLINE_KEYS maps to a
// getter/setter over the same controller methods the page rows use, so an inline write saves exactly like
// the row does. Getters read controller runes, so calling them from markup stays reactive.
import { QUICK_COMMAND_COMPLETION_SOUND_OPTIONS } from '../../lib/quickCommands';
import { WEB_SEARCH_ENGINES, type WebSearchEngine } from '../../lib/searchSettings';
import { STACK_EDITOR_FONT_OPTIONS, type TopBarWidgetKey } from '../../lib/shellPreferences';
import { STACK_TERMINAL_PROFILE_OPTIONS } from '../../lib/stackPopup';
import { BACKDROP_OPTIONS, isBackdropPreference } from './backdropController.svelte';
import type { ShellSettingsController } from './shellSettingsController.svelte';

export interface InlineOption { value: string; label: string }

export interface ToggleAdapter {
  control: 'toggle';
  get(): boolean;
  set(value: boolean): void;
  disabled?(): boolean;
}

export interface SelectAdapter {
  control: 'select';
  get(): string;
  set(value: string): void;
  options(): readonly InlineOption[];
  disabled?(): boolean;
}

export type InlineAdapter = ToggleAdapter | SelectAdapter;

const WEB_ENGINE_LABELS: Record<WebSearchEngine, string> = { google: 'Google', duckduckgo: 'DuckDuckGo', bing: 'Bing', brave: 'Brave' };
export const WEB_ENGINE_OPTIONS: readonly InlineOption[] = WEB_SEARCH_ENGINES.map((engine) => ({ value: engine, label: WEB_ENGINE_LABELS[engine] }));
const STACK_EDITOR_FONT_SELECT_OPTIONS: readonly InlineOption[] = STACK_EDITOR_FONT_OPTIONS.map((font) => ({ value: font.id, label: font.label }));
const STACK_TERMINAL_OPTIONS: readonly InlineOption[] = STACK_TERMINAL_PROFILE_OPTIONS.map(({ value, label }) => ({ value, label }));
const COMPLETION_SOUND_OPTIONS: readonly InlineOption[] = QUICK_COMMAND_COMPLETION_SOUND_OPTIONS.map(({ value, label }) => ({ value, label }));

type PreferenceToggle = 'compactDensity' | 'strongFocusRing' | 'reducedTransparency' | 'showSearchShortcutHint' | 'terminalScreenReaderMode' | 'use24HourTime' | 'showSeconds' | 'mediaWidget';

export function createSettingsInlineControls(shell: ShellSettingsController): Record<string, InlineAdapter> {
  const preference = (key: PreferenceToggle): ToggleAdapter => ({
    control: 'toggle',
    get: () => shell.preferences[key],
    set: (value) => shell.updatePreferences({ [key]: value })
  });
  // Patches only its own flag, merged over the current widgets so the other four switches keep their values.
  const topBarWidget = (key: TopBarWidgetKey): ToggleAdapter => ({
    control: 'toggle',
    get: () => shell.preferences.topBarWidgets[key],
    set: (value) => shell.updatePreferences({ topBarWidgets: { ...shell.preferences.topBarWidgets, [key]: value } })
  });
  const notLoaded = () => !shell.loaded;

  return {
    'appearance.fontId': {
      control: 'select',
      get: () => shell.preferences.fontId,
      set: shell.handleFontChange,
      options: () => shell.fontSelectOptions
    },
    'appearance.stackEditorFontId': {
      control: 'select',
      get: () => shell.preferences.stackEditorFontId,
      set: shell.handleStackEditorFontChange,
      options: () => STACK_EDITOR_FONT_SELECT_OPTIONS
    },
    'appearance.backdrop': {
      control: 'select',
      get: () => shell.preferences.backdrop,
      set: (value) => { if (isBackdropPreference(value)) shell.updatePreferences({ backdrop: value }); },
      options: () => BACKDROP_OPTIONS
    },
    'appearance.compactDensity': preference('compactDensity'),
    'appearance.strongFocusRing': preference('strongFocusRing'),
    'appearance.reducedTransparency': preference('reducedTransparency'),
    'appearance.showSearchShortcutHint': preference('showSearchShortcutHint'),
    'appearance.terminalScreenReaderMode': preference('terminalScreenReaderMode'),
    'clock.use24Hour': preference('use24HourTime'),
    'clock.showSeconds': preference('showSeconds'),
    'topBarWidgets.battery': topBarWidget('battery'),
    'topBarWidgets.network': topBarWidget('network'),
    'topBarWidgets.cpu': topBarWidget('cpu'),
    'topBarWidgets.memory': topBarWidget('memory'),
    'topBarWidgets.disk': topBarWidget('disk'),
    'topBar.mediaWidget': preference('mediaWidget'),
    'bars.lockTopBar': {
      control: 'toggle',
      get: () => shell.shellSettings.ui.lockTopBarHeight,
      set: (value) => shell.updateShellBarLock('top', value)
    },
    'bars.lockBottomBar': {
      control: 'toggle',
      get: () => shell.shellSettings.ui.lockBottomBarHeight,
      set: (value) => shell.updateShellBarLock('bottom', value)
    },
    'taskbar.showAllDesktops': {
      control: 'toggle',
      get: () => shell.shellSettings.taskbar?.showAllDesktops ?? false,
      set: (showAllDesktops) => void shell.saveSection((current) => ({ ...current, taskbar: { ...current.taskbar, showAllDesktops } })),
      disabled: notLoaded
    },
    'ui.secondaryMonitorBars': {
      control: 'toggle',
      get: () => shell.shellSettings.ui.secondaryMonitorBars ?? false,
      set: (secondaryMonitorBars) => void shell.saveSection((current) => ({ ...current, ui: { ...current.ui, secondaryMonitorBars } })),
      disabled: notLoaded
    },
    'search.clipboardHistory': {
      control: 'toggle',
      get: () => shell.search.clipboardHistory ?? false,
      set: shell.setClipboardHistory,
      disabled: notLoaded
    },
    'search.webEngine': {
      control: 'select',
      get: () => shell.selectedWebEngine,
      set: (value) => void shell.handleWebEngineChange(value),
      options: () => WEB_ENGINE_OPTIONS,
      disabled: notLoaded
    },
    'advanced.stackTerminalProfile': {
      control: 'select',
      get: () => shell.selectedStackTerminalProfile,
      set: (value) => void shell.handleStackTerminalProfileChange(value),
      options: () => STACK_TERMINAL_OPTIONS,
      disabled: notLoaded
    },
    'advanced.completionSound': {
      control: 'select',
      get: () => shell.selectedCompletionSound,
      set: (value) => void shell.handleCompletionSoundChange(value),
      options: () => COMPLETION_SOUND_OPTIONS,
      disabled: notLoaded
    }
  };
}
