import { SETTINGS_GROUPS, SETTINGS_PAGES, type SettingsPageId } from './settingsPages.js';

export type SettingKind = 'toggle' | 'select' | 'action' | 'field' | 'custom';

export interface SettingsRegistryEntry {
  id: string;
  page: SettingsPageId;
  label: string;
  keywords: readonly string[];
  kind: SettingKind;
  inline?: { control: 'toggle' | 'select'; key: string };
}

export interface SettingsSearchResult {
  entry: SettingsRegistryEntry;
  breadcrumb: string;
  score: number;
}

const toggle = (id: string, page: SettingsPageId, label: string, key: string, keywords: readonly string[]): SettingsRegistryEntry => ({
  id, page, label, keywords, kind: 'toggle', inline: { control: 'toggle', key }
});
const select = (id: string, page: SettingsPageId, label: string, key: string, keywords: readonly string[]): SettingsRegistryEntry => ({
  id, page, label, keywords, kind: 'select', inline: { control: 'select', key }
});
const plain = (
  kind: SettingKind,
  id: string,
  page: SettingsPageId,
  label: string,
  keywords: readonly string[]
): SettingsRegistryEntry => ({ id, page, label, keywords, kind });

export const SETTINGS_REGISTRY: readonly SettingsRegistryEntry[] = [
  // Appearance
  plain('select', 'appearance.theme', 'appearance', 'Theme', ['color scheme', 'dark', 'light', 'palette', 'skin']),
  plain('custom', 'appearance.theme-colors', 'appearance', 'Theme colors', ['custom theme', 'edit theme', 'duplicate theme', 'accent', 'palette']),
  select('appearance.font', 'appearance', 'Font', 'appearance.fontId', ['typeface', 'text', 'family']),
  select('appearance.stack-editor-font', 'appearance', 'Stack text editor font', 'appearance.stackEditorFontId', ['stack', 'editor', 'monospace', 'typeface']),
  plain('field', 'appearance.install-google-font', 'appearance', 'Install Google Font', ['custom font', 'download font', 'fonts.google.com', 'typeface']),
  select('appearance.panel-backdrop', 'appearance', 'Panel backdrop', 'appearance.backdrop', ['acrylic', 'mica', 'blur', 'background', 'material', 'transparency']),
  toggle('appearance.compact-density', 'appearance', 'Compact density', 'appearance.compactDensity', ['spacing', 'tight', 'dense', 'small']),
  toggle('appearance.strong-focus-rings', 'appearance', 'Strong focus rings', 'appearance.strongFocusRing', ['accessibility', 'outline', 'keyboard focus', 'highlight']),
  toggle('appearance.reduce-transparency', 'appearance', 'Reduce transparency', 'appearance.reducedTransparency', ['accessibility', 'opaque', 'solid', 'blur']),
  toggle('appearance.search-shortcut-hint', 'appearance', 'Search shortcut hint', 'appearance.showSearchShortcutHint', ['hint', 'tip', 'search bar', 'keyboard']),
  toggle('appearance.terminal-screen-reader-support', 'appearance', 'Terminal screen reader support', 'appearance.terminalScreenReaderMode', ['accessibility', 'narrator', 'nvda', 'jaws', 'a11y']),

  // Bars & clock
  plain('field', 'bars-clock.date-format', 'bars-clock', 'Date format', ['date', 'pattern', 'tokens', 'clock']),
  plain('custom', 'bars-clock.date-format-examples', 'bars-clock', 'Date format examples', ['date', 'preset', 'preview']),
  toggle('bars-clock.24-hour-time', 'bars-clock', '24-hour time', 'clock.use24Hour', ['24h', 'military', 'am pm', 'time format']),
  toggle('bars-clock.show-seconds', 'bars-clock', 'Show seconds', 'clock.showSeconds', ['time', 'clock', 'second hand']),
  toggle('bars-clock.widget-battery', 'bars-clock', 'Battery widget', 'topBarWidgets.battery', ['top bar', 'status', 'power', 'charge', 'laptop']),
  toggle('bars-clock.widget-network', 'bars-clock', 'Network widget', 'topBarWidgets.network', ['top bar', 'status', 'wifi', 'wi-fi', 'internet', 'ethernet', 'connection']),
  toggle('bars-clock.widget-cpu', 'bars-clock', 'CPU widget', 'topBarWidgets.cpu', ['top bar', 'status', 'processor', 'usage', 'load']),
  toggle('bars-clock.widget-memory', 'bars-clock', 'Memory widget', 'topBarWidgets.memory', ['top bar', 'status', 'ram', 'usage']),
  toggle('bars-clock.widget-disk', 'bars-clock', 'Disk widget', 'topBarWidgets.disk', ['top bar', 'status', 'storage', 'drive', 'free space']),
  toggle('bars-clock.show-all-desktops', 'bars-clock', 'Show windows from all desktops', 'taskbar.showAllDesktops', ['virtual desktop', 'task view', 'taskbar', 'bottom bar', 'windows', 'workspace']),
  toggle('bars-clock.secondary-monitor-bars', 'bars-clock', 'Show bars on other monitors', 'ui.secondaryMonitorBars', ['multiple monitors', 'second monitor', 'multi-monitor', 'secondary display', 'taskbar on all displays', 'all displays', 'extended desktop']),
  toggle('bars-clock.widget-media', 'bars-clock', 'Now playing', 'topBar.mediaWidget', ['top bar', 'music', 'spotify', 'media', 'song', 'player']),
  toggle('bars-clock.lock-top-bar','bars-clock', 'Lock top bar', 'bars.lockTopBar', ['shell bar', 'height', 'resize', 'header']),
  toggle('bars-clock.lock-bottom-bar', 'bars-clock', 'Lock bottom bar', 'bars.lockBottomBar', ['shell bar', 'height', 'resize', 'footer', 'taskbar']),

  // Shortcuts
  plain('custom', 'shortcuts.keyboard-shortcuts', 'shortcuts', 'Keyboard shortcuts', ['hotkeys', 'global', 'keybinding', 'capture', 'chord']),
  plain('custom', 'shortcuts.custom-shortcuts', 'shortcuts', 'Custom shortcuts', ['hotkey', 'quick command', 'launch', 'bind', 'add shortcut']),
  plain('custom', 'shortcuts.voice-command-shortcut', 'shortcuts', 'Voice command shortcut', ['hotkey', 'dictation', 'microphone', 'push to talk']),
  plain('custom', 'shortcuts.terminal-keybindings', 'shortcuts', 'Terminal keybindings', ['terminal', 'copy', 'paste', 'keys', 'reset', 'record']),

  // Speech
  plain('action', 'speech.download-speech-model', 'speech', 'Download speech model', ['speech model', 'parakeet', 'dictation', 'voice']),
  plain('action', 'speech.import-speech-model','speech', 'Import speech model', ['parakeet', 'dictation', 'voice', 'offline', 'archive', 'tar', 'install']),
  plain('action', 'speech.import-speech-model-folder', 'speech', 'Import speech model folder', ['parakeet', 'dictation', 'voice', 'offline', 'directory']),

  // Search
  toggle('search.clipboard-history', 'search', 'Clipboard history', 'search.clipboardHistory', ['clip', 'copy', 'paste', 'clipboard', 'history']),
  plain('custom', 'search.search-plugins', 'search', 'Search plugins', ['plugin', 'extension', 'json', 'enable', 'search-plugins folder']),
  select('search.web-search-engine', 'search', 'Web search engine', 'search.webEngine', ['google', 'duckduckgo', 'bing', 'brave', 'browser', 'web']),

  // Automation (both need a confirmation dialog, so not inline)
  plain('toggle', 'automation.allow-automation-changes', 'automation', 'Allow automation to make changes', ['cli', 'allow-local-automation', 'mutations', 'scripts', 'permission']),
  plain('toggle', 'automation.allow-voice-changes', 'automation', 'Allow voice commands to make changes', ['voice', 'mutations', 'dictation', 'permission', 'volume']),

  // Updates & power
  plain('action', 'updates-power.updates', 'updates-power', 'Updates', ['check for updates', 'install update', 'version', 'release notes', 'upgrade']),
  plain('action', 'updates-power.power', 'updates-power', 'Power', ['sleep', 'restart', 'shutdown', 'turn off', 'reboot']),

  // Advanced
  select('advanced.stack-browser-terminal', 'advanced', 'Stack Browser terminal', 'advanced.stackTerminalProfile', ['stack', 'profile', 'windows terminal', 'shell', 'powershell']),
  select('advanced.completion-sound', 'advanced', 'Completion sound', 'advanced.completionSound', ['quick command', 'chime', 'audio', 'notification', 'droplet', 'preview']),

  // Get started (last: on an equal rank the established settings come first)
  plain('custom', 'welcome.cheat-sheet', 'welcome', 'Keyboard shortcuts cheat sheet', ['hotkeys', 'keys', 'shortcut list', 'help', 'reference']),
  plain('action', 'welcome.replay-tour', 'welcome', 'Replay the tour', ['onboarding', 'welcome', 'tutorial', 'introduction', 'first run', 'help'])
];

export const SETTINGS_INLINE_KEYS: readonly string[] = SETTINGS_REGISTRY.flatMap((entry) => (entry.inline ? [entry.inline.key] : []));

const pageById = new Map(SETTINGS_PAGES.map((page) => [page.id, page]));
const groupById = new Map(SETTINGS_GROUPS.map((group) => [group.id, group]));
const MAX_RESULTS = 50;

export function settingsBreadcrumb(entry: SettingsRegistryEntry): string {
  const page = pageById.get(entry.page);
  const group = page ? groupById.get(page.group) : undefined;
  return `${group?.label ?? ''} › ${page?.label ?? ''} › ${entry.label}`;
}

// Lower is better. 4 = keyword, page or group match only.
function termRank(term: string, entry: SettingsRegistryEntry, label: string): number | null {
  if (label === term) return 0;
  if (label.startsWith(term)) return 1;
  if (label.split(/[^a-z0-9]+/).some((word) => word.startsWith(term))) return 2;
  if (label.includes(term)) return 3;
  const page = pageById.get(entry.page);
  const group = page ? groupById.get(page.group) : undefined;
  if (
    entry.keywords.some((keyword) => keyword.toLowerCase().includes(term)) ||
    page?.label.toLowerCase().includes(term) ||
    group?.label.toLowerCase().includes(term)
  ) {
    return 4;
  }
  return null;
}

export function searchSettings(query: string, entries: readonly SettingsRegistryEntry[] = SETTINGS_REGISTRY): SettingsSearchResult[] {
  const terms = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (terms.length === 0) return [];
  const results: { result: SettingsSearchResult; order: number }[] = [];
  entries.forEach((entry, order) => {
    const label = entry.label.toLowerCase();
    let worst = 0;
    for (const term of terms) {
      const rank = termRank(term, entry, label);
      if (rank === null) return;
      worst = Math.max(worst, rank);
    }
    results.push({ result: { entry, breadcrumb: settingsBreadcrumb(entry), score: 4 - worst }, order });
  });
  results.sort((a, b) => b.result.score - a.result.score || a.order - b.order);
  return results.slice(0, MAX_RESULTS).map((item) => item.result);
}
