// Component theme slots: palette tokens that name a concrete component paint (taskbar active tile, terminal tab,
// notification badge, ...) instead of a broad role. Each slot defaults to an alias of the generic token it replaces so
// every built-in and every pre-existing saved theme renders pixel-identically.
//
// `status: true` slots alias a fixed `--js-status-*` colour (defined as light-dark() in app.css). Custom palettes accept
// only hex or palette aliases, so the generated preset data must carry the theme-mode-resolved hex for those slots.
// An implementer may drop or merge a slot only by editing this catalog in the same change and reporting it.
const slot = (token, generic, group, label, extra = {}) => ({ token: `--js-${token}`, generic: `--js-${generic}`, group, label, ...extra });

export const COMPONENT_THEME_SLOTS = Object.freeze([
  slot('taskbar-bg', 'bg-bar', 'Taskbar', 'Taskbar fill'),
  slot('taskbar-border', 'color-border-soft', 'Taskbar', 'Taskbar border'),
  slot('taskbar-item-tint', 'color-text', 'Taskbar', 'Tile tint'),
  slot('taskbar-item-border', 'color-border', 'Taskbar', 'Tile border'),
  slot('taskbar-item-text', 'color-text', 'Taskbar', 'Tile text'),
  slot('taskbar-item-text-muted', 'color-text-muted', 'Taskbar', 'Tile muted text'),
  slot('taskbar-item-pressed-bg', 'color-control-active', 'Taskbar', 'Pressed tile'),
  slot('taskbar-item-active-tint', 'color-accent', 'Taskbar', 'Active tile', { followsLabel: 'Accent' }),
  slot('taskbar-group-active-bg', 'color-selected', 'Taskbar', 'Active group'),
  slot('taskbar-group-active-border', 'color-accent-border', 'Taskbar', 'Active group border'),
  slot('taskbar-activity', 'color-accent', 'Taskbar', 'Activity cue'),
  slot('taskbar-attention', 'status-warning', 'Taskbar', 'Attention band', { status: true }),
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
  slot('topbar-island-accent', 'color-accent', 'Top bar', 'Island highlight'),
  slot('topbar-complete', 'color-accent', 'Top bar', 'Completed cue'),

  slot('notification-bell', 'color-text', 'Notifications', 'Bell'),
  slot('notification-badge-bg', 'color-accent', 'Notifications', 'Notification badge'),
  slot('notification-flyout-bg', 'color-surface-raised', 'Notifications', 'Flyout'),
  slot('notification-flyout-border', 'color-border', 'Notifications', 'Flyout border'),
  slot('notification-toast-bg', 'bg-surface', 'Notifications', 'Toast'),
  slot('notification-toast-border', 'color-border-soft', 'Notifications', 'Toast border'),
  slot('notification-toast-success', 'status-success', 'Notifications', 'Toast success', { status: true }),
  slot('notification-toast-failed', 'status-error', 'Notifications', 'Toast failed', { status: true }),

  slot('terminal-header-bg', 'bg-bar', 'Terminal', 'Header'),
  slot('terminal-tab-text', 'color-text-muted', 'Terminal', 'Tab text'),
  slot('terminal-tab-active-tint', 'color-accent', 'Terminal', 'Active tab', { followsLabel: 'Accent' }),
  slot('terminal-tab-active-text', 'color-text-strong', 'Terminal', 'Active tab text'),
  slot('terminal-pane-focus-border', 'color-accent-border', 'Terminal', 'Focused pane border'),
  slot('terminal-cursor', 'color-accent', 'Terminal', 'Cursor')
]);

export const COMPONENT_THEME_SLOT_TOKENS = Object.freeze(COMPONENT_THEME_SLOTS.map((entry) => entry.token));
export const COMPONENT_THEME_GROUPS = Object.freeze(['Taskbar', 'Top bar', 'Notifications', 'Terminal']);
export const COMPONENT_SLOT_PREFIX = /^--js-(?:taskbar|topbar|notification|terminal|gallery)-/;
