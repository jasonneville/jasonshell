export type SettingsGroupId = 'personalize' | 'input' | 'search-automation' | 'system';
export type SettingsPageId =
  | 'welcome'
  | 'appearance'
  | 'bars-clock'
  | 'shortcuts'
  | 'speech'
  | 'search'
  | 'automation'
  | 'updates-power'
  | 'advanced';

export const SETTINGS_GROUPS: readonly { id: SettingsGroupId; label: string }[] = [
  { id: 'personalize', label: 'Personalize' },
  { id: 'input', label: 'Input' },
  { id: 'search-automation', label: 'Search & automation' },
  { id: 'system', label: 'System' }
];

export const SETTINGS_PAGES: readonly { id: SettingsPageId; group: SettingsGroupId; label: string; icon: string }[] = [
  { id: 'welcome', group: 'personalize', label: 'Get started', icon: 'flag' },
  { id: 'appearance', group: 'personalize', label: 'Appearance', icon: 'palette' },
  { id: 'bars-clock', group: 'personalize', label: 'Bars & clock', icon: 'clock' },
  { id: 'shortcuts', group: 'input', label: 'Shortcuts', icon: 'keyboard' },
  { id: 'speech', group: 'input', label: 'Speech', icon: 'mic' },
  { id: 'search', group: 'search-automation', label: 'Search', icon: 'search' },
  { id: 'automation', group: 'search-automation', label: 'Automation', icon: 'bolt' },
  { id: 'updates-power', group: 'system', label: 'Updates & power', icon: 'refresh' },
  { id: 'advanced', group: 'system', label: 'Advanced', icon: 'sliders' }
];

// Get started is first in the sidebar, but Settings opens on it only while the first-run tour is incomplete.
export const DEFAULT_SETTINGS_PAGE: SettingsPageId = 'appearance';
