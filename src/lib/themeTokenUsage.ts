import { THEME_PALETTE_TOKENS } from './themePalette.js';

/** Regions of the schematic shell drawn by ThemeUsageMap.svelte (each is a `data-region`). */
export type ThemeMapRegion =
  | 'backdrop'
  | 'top-bar' | 'top-bar-button' | 'top-bar-active'
  | 'panel' | 'panel-title' | 'panel-text' | 'panel-muted' | 'panel-subtle' | 'divider'
  | 'input' | 'row-hover' | 'row-selected' | 'card'
  | 'editor-selection' | 'editor-selection-inactive'
  | 'status-success' | 'status-warning' | 'status-error' | 'status-info'
  | 'panel-button' | 'accent-button' | 'focus-ring' | 'accent-chip' | 'scrollbar'
  | 'terminal' | 'terminal-tabs' | 'terminal-cursor'
  | 'bottom-bar' | 'taskbar-item' | 'taskbar-active';

export const THEME_MAP_REGIONS: readonly ThemeMapRegion[] = Object.freeze([
  'backdrop', 'top-bar', 'top-bar-button', 'top-bar-active',
  'panel', 'panel-title', 'panel-text', 'panel-muted', 'panel-subtle', 'divider',
  'input', 'row-hover', 'row-selected', 'card', 'editor-selection', 'editor-selection-inactive',
  'status-success', 'status-warning', 'status-error', 'status-info',
  'panel-button', 'accent-button', 'focus-ring', 'accent-chip', 'scrollbar',
  'terminal', 'terminal-tabs', 'terminal-cursor', 'bottom-bar', 'taskbar-item', 'taskbar-active'
]);

export interface ThemeTokenUsage {
  token: string;
  /** Plain-language list of where the shell paints this token. */
  summary: string;
  regions: readonly ThemeMapRegion[];
}

// Derived from the stylesheets that read each variable (src/**/*.css, *.svelte) and
// from aliases in the built-in palettes (for example Surface fill -> Raised surface).
const USAGE: Readonly<Record<string, readonly [string, readonly ThemeMapRegion[]]>> = {
  '--js-color-bg': ['terminal backdrop, dialog scrims and the base tint behind translucent panels', ['backdrop', 'terminal']],
  '--js-color-text': ['primary text: panel and card body text, bar labels, terminal text', ['panel-text', 'terminal']],
  '--js-color-text-strong': ['headings, selected labels and hovered button text', ['panel-title', 'row-selected', 'top-bar-active', 'taskbar-active']],
  '--js-color-text-muted': ['secondary labels, descriptions, captions and top bar chips', ['panel-muted', 'top-bar-button']],
  '--js-color-text-subtle': ['hints, placeholders and tertiary labels', ['panel-subtle']],
  '--js-color-surface': ['terminal background, bottom bar menus and command transcripts', ['terminal']],
  '--js-color-surface-raised': ['raised cards and dialogs; through its aliases, panel fill and the top and bottom bar fill', ['card', 'panel', 'top-bar', 'bottom-bar']],
  '--js-color-surface-sunken': ['text inputs, selects, editor wells and sunken lists', ['input']],
  '--js-color-surface-overlay': ['subtle overlay fills: top bar chips, bottom bar buttons, progress tracks', ['top-bar-button', 'taskbar-item']],
  '--js-color-control': ['secondary button fill (through the Control fill alias)', ['panel-button']],
  '--js-color-control-hover': ['hover fill for buttons, list rows and menu items', ['row-hover']],
  '--js-color-control-active': ['pressed buttons and, through the Active fill alias, active taskbar items', ['taskbar-active']],
  '--js-color-border': ['panel outlines, input and button borders', ['panel', 'input', 'panel-button']],
  '--js-color-border-soft': ['dividers, bar edges and chip outlines', ['divider', 'top-bar', 'top-bar-button', 'bottom-bar']],
  '--js-color-accent': ['primary buttons, links, progress bars, active taskbar and terminal tab tint, terminal cursor and recording state', ['accent-button', 'terminal-cursor', 'terminal-tabs']],
  '--js-color-accent-soft': ['active top bar item, tags and highlighted list items', ['top-bar-active', 'accent-chip']],
  '--js-color-accent-border': ['active item outlines, focused inputs and tag borders', ['top-bar-active', 'accent-chip']],
  '--js-color-selected': ['selected list rows, menu options and radio choices', ['row-selected']],
  '--js-stack-editor-selection': ['Stack text editor: selected text while the editor has focus', ['editor-selection']],
  '--js-stack-editor-selection-inactive': ['Stack text editor: selected text while the editor is not focused', ['editor-selection-inactive']],
  '--js-color-success': ['success status fill (inline status, git added, process states)', ['status-success']],
  '--js-color-success-border': ['success status outlines and completed progress', ['status-success']],
  '--js-color-info': ['information status fill', ['status-info']],
  '--js-color-warning': ['warning status fill and top bar warnings', ['status-warning']],
  '--js-color-warning-border': ['warning status outlines', ['status-warning']],
  '--js-color-error': ['error status fill and danger button fill', ['status-error']],
  '--js-color-error-border': ['error status outlines and invalid field borders', ['status-error']],
  '--js-color-error-text': ['error messages and danger button labels', ['status-error']],
  '--js-shadow-raised': ['shadow under raised cards and menus', ['card']],
  '--js-shadow-panel': ['shadow under floating panels', ['panel']],
  '--js-focus-ring': ['keyboard focus ring around buttons and fields', ['focus-ring']],
  '--js-inset-highlight': ['top-edge highlight on bars, cards, buttons and the active terminal tab', ['top-bar', 'bottom-bar', 'card', 'terminal-tabs']],
  '--js-bg-surface': ['floating panel fill (Settings, search, popups)', ['panel']],
  '--js-bg-bar': ['top and bottom bar fill and terminal header, tinted for the active terminal tab', ['top-bar', 'bottom-bar', 'terminal-tabs']],
  '--js-bg-control': ['control fill for buttons, radio groups and terminal controls', ['panel-button']],
  '--js-bg-active': ['active taskbar item, current calendar day and checked choices', ['taskbar-active']],
  '--js-scrollbar-thumb': ['scrollbar thumbs in panels and lists', ['scrollbar']],
  '--js-scrollbar-track': ['scrollbar tracks in panels and lists', ['scrollbar']]
};

export function getThemeTokenUsage(token: string): ThemeTokenUsage {
  const entry = THEME_PALETTE_TOKENS.includes(token) ? USAGE[token] : undefined;
  if (!entry) throw new Error(`Unknown theme token: ${token}`);
  return { token, summary: entry[0], regions: entry[1] };
}
