// Component theme slots: palette tokens that name a concrete component paint (taskbar active tile, terminal tab,
// notification badge, ...) instead of a broad role. Each defaults to an alias of the generic token it replaces, so
// built-in and pre-existing saved themes look unchanged. This is the editor's catalog: group and friendly label per
// slot. The palette engine owns the token list itself (builtinThemePalettes.generated.ts).

export type ComponentThemeGroup = 'Taskbar' | 'Top bar' | 'Notifications' | 'Terminal';

export interface ComponentThemeSlot {
  token: string;
  /** Generic role the slot follows by default. */
  generic: string;
  group: ComponentThemeGroup;
  /** Friendly field label: the visible caption and the accessible name, so it is unique across all groups. */
  label: string;
  /** Default is a fixed status color (stored as a theme-mode-resolved hex, so it never shows as linked). */
  status?: boolean;
}

const slot = (token: string, generic: string, group: ComponentThemeGroup, label: string, status = false): ComponentThemeSlot =>
  ({ token: `--js-${token}`, generic: `--js-${generic}`, group, label, ...(status ? { status } : {}) });

export const COMPONENT_THEME_SLOTS: readonly ComponentThemeSlot[] = Object.freeze([
  slot('taskbar-bg', 'bg-bar', 'Taskbar', 'Taskbar fill'),
  slot('taskbar-border', 'color-border-soft', 'Taskbar', 'Taskbar border'),
  slot('taskbar-item-tint', 'color-text', 'Taskbar', 'Tile tint'),
  slot('taskbar-item-border', 'color-border', 'Taskbar', 'Tile border'),
  slot('taskbar-item-text', 'color-text', 'Taskbar', 'Tile text'),
  slot('taskbar-item-text-muted', 'color-text-muted', 'Taskbar', 'Tile muted text'),
  slot('taskbar-item-pressed-bg', 'color-control-active', 'Taskbar', 'Pressed tile'),
  slot('taskbar-item-active-tint', 'color-accent', 'Taskbar', 'Active tile'),
  slot('taskbar-group-active-bg', 'color-selected', 'Taskbar', 'Active group'),
  slot('taskbar-group-active-border', 'color-accent-border', 'Taskbar', 'Active group border'),
  slot('taskbar-activity', 'color-accent', 'Taskbar', 'Activity cue'),
  slot('taskbar-attention', 'status-warning', 'Taskbar', 'Attention band', true),
  slot('taskbar-toast', 'color-warning-border', 'Taskbar', 'Notification cue'),
  slot('taskbar-launcher-bg', 'color-surface-overlay', 'Taskbar', 'Launcher'),
  slot('taskbar-launcher-text', 'color-text-muted', 'Taskbar', 'Launcher text'),

  slot('topbar-bg', 'bg-bar', 'Top bar', 'Top bar fill'),
  slot('topbar-border', 'color-border-soft', 'Top bar', 'Top bar border'),
  slot('topbar-button-text', 'color-text', 'Top bar', 'Button text'),
  slot('topbar-button-hover-bg', 'color-control-hover', 'Top bar', 'Button hover'),
  slot('topbar-button-hover-border', 'color-accent-border', 'Top bar', 'Button hover border'),
  slot('topbar-clock-text', 'color-text', 'Top bar', 'Clock'),
  slot('topbar-clock-date', 'color-text-muted', 'Top bar', 'Clock date'),
  // Not "Island accent": substring role queries for the core "Accent hex" field would also match it.
  slot('topbar-island-accent', 'color-accent', 'Top bar', 'Island highlight'),
  slot('topbar-complete', 'color-accent', 'Top bar', 'Completed cue'),

  slot('notification-bell', 'color-text', 'Notifications', 'Bell'),
  slot('notification-badge-bg', 'color-accent', 'Notifications', 'Notification badge'),
  slot('notification-flyout-bg', 'color-surface-raised', 'Notifications', 'Flyout'),
  slot('notification-flyout-border', 'color-border', 'Notifications', 'Flyout border'),
  slot('notification-toast-bg', 'bg-surface', 'Notifications', 'Toast'),
  slot('notification-toast-border', 'color-border-soft', 'Notifications', 'Toast border'),
  slot('notification-toast-success', 'status-success', 'Notifications', 'Toast success', true),
  slot('notification-toast-failed', 'status-error', 'Notifications', 'Toast failed', true),

  slot('terminal-header-bg', 'bg-bar', 'Terminal', 'Header'),
  slot('terminal-tab-text', 'color-text-muted', 'Terminal', 'Tab text'),
  slot('terminal-tab-active-tint', 'color-accent', 'Terminal', 'Active tab'),
  slot('terminal-tab-active-text', 'color-text-strong', 'Terminal', 'Active tab text'),
  slot('terminal-pane-focus-border', 'color-accent-border', 'Terminal', 'Focused pane border'),
  slot('terminal-cursor', 'color-accent', 'Terminal', 'Cursor')
]);

export const COMPONENT_THEME_GROUPS: readonly ComponentThemeGroup[] = Object.freeze(['Taskbar', 'Top bar', 'Notifications', 'Terminal']);

const slotTokens = new Set(COMPONENT_THEME_SLOTS.map((entry) => entry.token));

export function isComponentThemeSlot(token: string): boolean {
  return slotTokens.has(token);
}

/** The palette token a bare alias value points at (`var(--js-color-accent)` -> `--js-color-accent`), else null. */
export function linkedThemeToken(value: string): string | null {
  return value.trim().match(/^var\(\s*(--js-[a-z0-9-]+)\s*\)$/i)?.[1] ?? null;
}
