import { loadSavedThemeState, persistThemeSelection, type SavedThemeState } from './themePersistence.js';
import { THEME_PALETTE_TOKENS, getPresetThemePalette, isComponentSlotToken, getThemePaletteColorLayers, resolveThemePaletteColor, validateCustomTheme, type CustomTheme } from './themePalette.js';
import { installThemePreviewSync, previewSelectionGuard, requestPreviewSelection, currentPreviewTheme, reportThemeSyncError } from './themePreview.js';
import { paintBackdropTint } from './backdropPaint.js';
import { uiState } from './uiState.js';

export const SHELL_THEME_STORAGE_KEY = 'jasonshell.theme';

export type ShellThemeMode = 'dark' | 'light';

export interface ShellTheme {
  id: string;
  label: string;
  family: string;
  mode: ShellThemeMode;
  accent: string;
}

export interface ThemeStorageLike {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export interface ThemeDocumentElementLike {
  dataset: Record<string, string | undefined>;
  style?: {
    colorScheme?: string;
    setProperty?(name: string, value: string): void;
    removeProperty?(name: string): string | void;
  };
}

export const SHELL_THEMES = [
  { id: 'base-dark', label: 'Base Dark', family: 'JasonShell', mode: 'dark', accent: '#8aa7ff' },
  { id: 'base-light', label: 'Base Light', family: 'JasonShell', mode: 'light', accent: '#2563eb' },
  { id: 'monokai', label: 'Monokai', family: 'Editor', mode: 'dark', accent: '#a6e22e' },
  { id: 'atom-one-dark', label: 'Atom One Dark', family: 'Editor', mode: 'dark', accent: '#61afef' },
  { id: 'atom-one-light', label: 'Atom One Light', family: 'Editor', mode: 'light', accent: '#386fe8' },
  { id: 'nord', label: 'Nord', family: 'Editor', mode: 'dark', accent: '#88c0d0' },
  { id: 'dracula', label: 'Dracula', family: 'Editor', mode: 'dark', accent: '#bd93f9' },
  { id: 'solarized-dark', label: 'Solarized Dark', family: 'Editor', mode: 'dark', accent: '#3f9fe8' },
  { id: 'solarized-light', label: 'Solarized Light', family: 'Editor', mode: 'light', accent: '#0078be' },
  { id: 'github-dark', label: 'GitHub Dark', family: 'Application', mode: 'dark', accent: '#2f81f7' },
  { id: 'github-light', label: 'GitHub Light', family: 'Application', mode: 'light', accent: '#0969da' },
  { id: 'gruvbox-dark', label: 'Gruvbox Dark', family: 'Editor', mode: 'dark', accent: '#fabd2f' },
  { id: 'gruvbox-light', label: 'Gruvbox Light', family: 'Editor', mode: 'light', accent: '#a06300' },
  { id: 'tokyo-night', label: 'Tokyo Night', family: 'Editor', mode: 'dark', accent: '#7aa2f7' },
  { id: 'catppuccin-mocha', label: 'Catppuccin Mocha', family: 'Editor', mode: 'dark', accent: '#cba6f7' },
  { id: 'ayu-dark', label: 'Ayu Dark', family: 'Editor', mode: 'dark', accent: '#ffcc66' },
  { id: 'night-owl', label: 'Night Owl', family: 'Editor', mode: 'dark', accent: '#82aaff' },
  { id: 'palenight', label: 'Palenight', family: 'Editor', mode: 'dark', accent: '#c792ea' },
  { id: 'one-dark-pro', label: 'One Dark Pro', family: 'Editor', mode: 'dark', accent: '#61afef' },
  { id: 'material-ocean', label: 'Material Ocean', family: 'Editor', mode: 'dark', accent: '#80cbc4' },
  { id: 'everforest-dark', label: 'Everforest Dark', family: 'Editor', mode: 'dark', accent: '#a7c080' },
  { id: 'rose-pine-moon', label: 'Rose Pine Moon', family: 'Editor', mode: 'dark', accent: '#ebbcba' },
  { id: 'oceanic-next', label: 'Oceanic Next', family: 'Editor', mode: 'dark', accent: '#74b9ff' },
  { id: 'shades-of-purple', label: 'Shades of Purple', family: 'Editor', mode: 'dark', accent: '#a599e9' },
  { id: 'kanagawa-wave', label: 'Kanagawa Wave', family: 'Editor', mode: 'dark', accent: '#7e9cd8' },
  { id: 'vitesse-dark', label: 'Vitesse Dark', family: 'Editor', mode: 'dark', accent: '#e2b776' },
  { id: 'aura-dark', label: 'Aura Dark', family: 'Editor', mode: 'dark', accent: '#a277ff' },
  { id: 'horizon', label: 'Horizon', family: 'Editor', mode: 'dark', accent: '#fc6787' },
  { id: 'moonlight-ii', label: 'Moonlight II', family: 'Editor', mode: 'dark', accent: '#82aaff' },
  { id: 'synthwave-84', label: "SynthWave '84", family: 'Editor', mode: 'dark', accent: '#ff7edb' },
  { id: 'github-dark-dimmed', label: 'GitHub Dark Dimmed', family: 'Application', mode: 'dark', accent: '#559ef8' },
  { id: 'tomorrow-night', label: 'Tomorrow Night', family: 'Editor', mode: 'dark', accent: '#81a2be' },
  { id: 'noctis', label: 'Noctis', family: 'Editor', mode: 'dark', accent: '#85a2ff' },
  { id: 'andromeda', label: 'Andromeda', family: 'Editor', mode: 'dark', accent: '#04d9c4' }
] as const satisfies readonly ShellTheme[];

for (const theme of SHELL_THEMES) Object.freeze(theme);
Object.freeze(SHELL_THEMES);

export type ShellThemeId = (typeof SHELL_THEMES)[number]['id'];

export const defaultShellThemeId: ShellThemeId = 'base-dark';

const THEME_IDS = new Set<string>(SHELL_THEMES.map((theme) => theme.id));

export function shellThemeOptions(): ShellTheme[] {
  return [...SHELL_THEMES.map((theme) => ({ ...theme })), ...getSavedThemeState().customThemes.map(customThemeOption)];
}

export function normalizeShellThemeId(value: unknown): ShellThemeId {
  return typeof value === 'string' && THEME_IDS.has(value)
    ? (value as ShellThemeId)
    : defaultShellThemeId;
}

export function shellThemeById(value: unknown): ShellTheme {
  const id = normalizeShellThemeId(value);
  return SHELL_THEMES.find((theme) => theme.id === id) ?? SHELL_THEMES[0];
}

/** The selected theme: Rust's confirmed value, else the first-paint cache (or the given cache). */
export function storedShellThemeId(storage?: ThemeStorageLike | null): string {
  return loadSavedThemeState(storage).state.selectedId;
}

export function getInitialShellThemeId(): string {
  return storedShellThemeId();
}

export function applyShellTheme(
  value: unknown,
  options: {
    documentElement?: ThemeDocumentElementLike | null;
    storage?: ThemeStorageLike | null;
  } = {}
): ShellTheme {
  // Applying never persists: selection is saved with `selectShellTheme` (Rust owns it).
  // `storage` reads a specific first-paint cache; `null` means this window's cache.
  const state = loadSavedThemeState(options.storage === undefined ? undefined : options.storage ?? browserStorage()).state;
  const custom = state.customThemes.find((item) => item.id === value);
  const theme = custom ? customThemeOption(custom) : shellThemeById(value);
  const documentElement = options.documentElement ?? browserDocumentElement();
  if (documentElement) {
    applyThemeToElement(custom ?? theme.id, documentElement);
    if (documentElement.style) {
      documentElement.style.colorScheme = theme.mode;
    }
  }

  return theme;
}

function browserStorage(): ThemeStorageLike | null {
  try { return typeof window === 'undefined' ? null : window.localStorage; } catch { return null; }
}

function customThemeOption(theme: CustomTheme): ShellTheme {
  return { id: theme.id, label: theme.label, family: 'Custom', mode: theme.mode, accent: resolveThemePaletteColor(theme.palette, '--js-color-accent') };
}

export function getSavedThemeState(): SavedThemeState { return loadSavedThemeState().state; }
/**
 * Pickers follow the saved themes through the shared UI-state client: each
 * accepted `themes` change reaches a listener once (its own saves included),
 * and a listener always starts with the current state.
 */
export function subscribeShellThemes(listener: (state: SavedThemeState) => void): () => void {
  const stop = uiState().subscribe((_snapshot, changed) => {
    if (!changed.has('themes')) return;
    try { listener(getSavedThemeState()); } catch { reportThemeSyncError('Theme was saved, but a picker could not refresh'); }
  });
  listener(getSavedThemeState());
  return stop;
}
/** Re-apply the saved selection unless a draft is previewing it. */
export function refreshSavedThemes(): void {
  if (!currentPreviewTheme()) applyShellTheme(getSavedThemeState().selectedId);
}

/**
 * Follow the Rust-owned theme state in this window: paint from the first-paint
 * cache now, apply every accepted `themes` change exactly once (this window's own
 * saves included, via the same revision-ordered path), and run the ephemeral
 * cross-window draft-preview channel. The caller (`App.svelte`) starts the shared
 * `uiState().start()` once; nothing else listens to storage or BroadcastChannel
 * for saved themes.
 */
export function installShellThemeSync(): () => void {
  applyShellTheme(storedShellThemeId(), { storage: null });
  const stopFollowing = uiState().subscribe((_snapshot, changed) => {
    if (changed.has('themes')) refreshSavedThemes();
  });
  // A snapshot may already have arrived before this component mounted.
  if (uiState().snapshot) refreshSavedThemes();
  const uninstallPreview = installThemePreviewSync();
  return () => {
    uninstallPreview();
    stopFollowing();
  };
}
export function applyThemeToElement(value: string | CustomTheme, element: ThemeDocumentElementLike | null = browserDocumentElement()): void {
  if (!element) return;
  if (typeof value === 'string') {
    const theme = shellThemeById(value);
    delete element.dataset.customTheme;
    element.dataset.theme = theme.id;
    for (const name of [...THEME_PALETTE_TOKENS, '--js-focus-color']) element.style?.removeProperty?.(name.replace('--js-', '--js-custom-'));
    if (element.style) element.style.colorScheme = theme.mode;
    paintBackdropTint(element, getPresetThemePalette(theme.id));
    return;
  }
  const theme = validateCustomTheme(value);
  element.dataset.theme = theme.baseBuiltinId;
  element.dataset.customTheme = theme.id;
  if (element.style) element.style.colorScheme = theme.mode;
  // The editable focus ring is a translucent shadow; outlines need its tint as an
  // opaque color. Aliases and mixes are made opaque by app.css instead.
  const focusColor = getThemePaletteColorLayers(theme.palette, '--js-focus-ring')[0]
    .replace(/^(#[0-9a-f]{6})[0-9a-f]{2}$|^(#[0-9a-f]{3})[0-9a-f]$/i, '$1$2')
    .replace(/^rgba\((.*),[^,]*\)$/, 'rgb($1)');
  for (const [name, color] of [...Object.entries(theme.palette), ['--js-focus-color', focusColor]]) {
    // A component slot still linked to a generic role resolves through the LIVE role (not its custom input), so
    // reduced-transparency and forced-colors overrides on the role flow through; edited slots stay fixed.
    const linkedRole = isComponentSlotToken(name) ? color.match(/^var\((--js-[\w-]+)\)$/)?.[1] : undefined;
    const value = linkedRole && !isComponentSlotToken(linkedRole)
      ? color
      : color.replace(/var\((--js-[\w-]+)\)/g, (_match, ref: string) => `var(${ref.replace('--js-', '--js-custom-')})`);
    element.style?.setProperty?.(name.replace('--js-', '--js-custom-'), value);
  }
  paintBackdropTint(element, theme.palette);
}

export const THEME_SELECTION_DEADLINE_MS = 30_000;
/**
 * Select a theme. With a draft open the editor asks first (keep editing or
 * discard); otherwise the selection is committed. Any window may select: the
 * compare-and-swap in Rust is the only arbiter, so there is no "authority" window.
 */
export async function requestShellThemeSelection(id: string): Promise<boolean> {
  if (previewSelectionGuard()) return requestPreviewSelection(id, Date.now() + THEME_SELECTION_DEADLINE_MS);
  await commitShellThemeSelection(id);
  return true;
}
/** Persist the selection; the accepted change applies it everywhere, here included. */
export async function commitShellThemeSelection(id: string): Promise<void> {
  await persistThemeSelection(id);
}

function browserDocumentElement(): ThemeDocumentElementLike | null {
  return typeof document === 'undefined' ? null : document.documentElement;
}
