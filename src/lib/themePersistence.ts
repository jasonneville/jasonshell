import { defaultShellThemeId, normalizeShellThemeId, SHELL_THEME_STORAGE_KEY, type ThemeStorageLike } from './themes.js';
import { validateCustomTheme, type CustomTheme } from './themePalette.js';
import { uiState } from './uiState.js';

export const SAVED_THEMES_STORAGE_KEY = 'jasonshell.themes.v1';
export const MAX_CUSTOM_THEMES = 100;
export const MAX_THEME_STORAGE_BYTES = 512 * 1024;
export interface SavedThemeState {
  version: 1;
  /** The Rust section revision as a string; `initial` until anything is stored. */
  revision: string;
  selectedId: string;
  customThemes: CustomTheme[];
}
export interface ThemeLoadResult {
  state: SavedThemeState;
  error: string | null;
  readOnly: boolean;
  initial: boolean;
}
export function emptyThemeState(selectedId: string = defaultShellThemeId): SavedThemeState {
  return { version: 1, revision: 'initial', selectedId, customThemes: [] };
}
/** localStorage is only the first-paint cache and the one-time migration source. */
export function themeStorage(): ThemeStorageLike | null {
  try { return typeof window === 'undefined' ? null : window.localStorage; } catch { return null; }
}

export function validateSavedThemeState(input: unknown): SavedThemeState {
  if (!input || typeof input !== 'object' || Array.isArray(input)) throw new Error('Invalid saved themes');
  const value = input as Record<string, unknown>;
  if (value.version !== 1) throw new Error('Unsupported theme schema');
  if (typeof value.revision !== 'string' || !/^[\w:.-]{1,160}$/.test(value.revision)) throw new Error('Invalid saved revision');
  if (!Array.isArray(value.customThemes) || value.customThemes.length > MAX_CUSTOM_THEMES) throw new Error('At most 100 custom themes are supported');
  const customThemes = value.customThemes.map(validateCustomTheme);
  if (new Set(customThemes.map((theme) => theme.id)).size !== customThemes.length) throw new Error('Duplicate custom theme IDs');
  const selectedId = customThemes.some((theme) => theme.id === value.selectedId)
    ? value.selectedId as string : normalizeShellThemeId(value.selectedId);
  return { version: 1, revision: value.revision, selectedId, customThemes };
}

/**
 * Reads a localStorage copy (the first-paint cache). Never writes. Unsupported
 * future data is read-only. Production code uses [`loadSavedThemeState`], which
 * prefers the Rust-confirmed snapshot.
 */
export function loadLocalThemeCache(storage: ThemeStorageLike | null = themeStorage()): ThemeLoadResult {
  try {
    const raw = storage?.getItem(SAVED_THEMES_STORAGE_KEY);
    if (raw == null) return { state: emptyThemeState(normalizeShellThemeId(storage?.getItem(SHELL_THEME_STORAGE_KEY))), error: null, readOnly: !storage, initial: true };
    if (new TextEncoder().encode(raw).byteLength > MAX_THEME_STORAGE_BYTES) throw new Error('Saved themes exceed 512KiB');
    const parsed: unknown = JSON.parse(raw);
    if (parsed && typeof parsed === 'object' && 'version' in parsed && typeof parsed.version === 'number' && parsed.version > 1) {
      return { state: emptyThemeState(), error: 'Themes were saved by a newer version; existing data is protected', readOnly: true, initial: false };
    }
    return { state: validateSavedThemeState(parsed), error: null, readOnly: false, initial: false };
  } catch (error) {
    return { state: emptyThemeState(), error: error instanceof Error ? error.message : 'Cannot read saved themes', readOnly: true, initial: false };
  }
}

/**
 * The themes the window should show: the Rust snapshot once one is confirmed, otherwise the
 * first-paint cache (offline / before the first load). Where Rust has no themes yet (never
 * migrated) or is read-only (newer schema), the cache keeps being shown rather than Base Dark;
 * an unreadable or newer-schema cache stays read-only with its error and is never mirrored over.
 * An explicit `storage` reads that cache only.
 */
export function loadSavedThemeState(storage?: ThemeStorageLike | null): ThemeLoadResult {
  if (storage !== undefined) return loadLocalThemeCache(storage);
  const client = uiState();
  const local = loadLocalThemeCache(client.firstPaintStorage());
  const snapshot = client.snapshot;
  if (!snapshot) return local;
  if (snapshot.readOnly) {
    return { state: local.state, error: snapshot.error ?? 'Saved themes are read-only', readOnly: true, initial: false };
  }
  if (snapshot.themes.value == null) {
    if (local.readOnly && local.error) return local;
    // Not migrated yet: keep showing the local copy; the first save carries it into Rust.
    return { state: { ...local.state, revision: 'initial' }, error: null, readOnly: false, initial: local.initial };
  }
  try {
    const value = snapshot.themes.value as Record<string, unknown>;
    return { state: validateSavedThemeState({ ...value, revision: String(snapshot.themes.revision) }), error: null, readOnly: false, initial: false };
  } catch (error) {
    return { state: emptyThemeState(), error: error instanceof Error ? error.message : 'Cannot read saved themes', readOnly: true, initial: false };
  }
}

function expectedSectionRevision(revision: string): number {
  if (revision === 'initial') return 0;
  if (/^\d+$/.test(revision)) return Number(revision);
  throw new Error('Saved themes are not loaded yet; retry in a moment');
}

/** Loaded state for a write: waits for the first load and migration attempt, then reads the revision. */
async function loadedForWrite(): Promise<ThemeLoadResult> {
  const client = uiState();
  await client.whenSettled();
  if (!client.snapshot) await client.load();
  return loadSavedThemeState();
}

/** One compare-and-swap save publishes collection and selection together. */
export async function saveThemeState(state: SavedThemeState, expectedRevision: string): Promise<SavedThemeState> {
  const client = uiState();
  const current = await loadedForWrite();
  if (current.readOnly) throw new Error(current.error ?? 'Theme storage is unavailable');
  if (current.state.revision !== expectedRevision) throw new Error('Saved themes changed in another window; reload and retry');
  const validated = validateSavedThemeState({ ...state, revision: 'pending' });
  const json = JSON.stringify(validated);
  if (new TextEncoder().encode(json).byteLength > MAX_THEME_STORAGE_BYTES) throw new Error('Saved themes exceed 512KiB');
  await client.save('themes', validated, expectedSectionRevision(expectedRevision));
  return loadSavedThemeState().state;
}

/** Theme writes run one at a time per window, so two quick ones never race each other's revision. */
function themeWrite<T>(task: () => Promise<T>): Promise<T> {
  return uiState().serial('themes', task);
}

export const persistCustomTheme = (theme: CustomTheme, expectedThemeRevision: number | null): Promise<SavedThemeState> =>
  themeWrite(() => writeCustomTheme(theme, expectedThemeRevision));

async function writeCustomTheme(theme: CustomTheme, expectedThemeRevision: number | null): Promise<SavedThemeState> {
  const loaded = await loadedForWrite();
  if (loaded.readOnly) throw new Error(loaded.error ?? 'Theme storage unavailable');
  const current = loaded.state.customThemes.find((item) => item.id === theme.id);
  if ((current?.revision ?? null) !== expectedThemeRevision) throw new Error('This theme changed or was deleted in another window');
  if (current && (theme.baseBuiltinId !== current.baseBuiltinId || JSON.stringify(validateCustomTheme(theme).startingPalette) !== JSON.stringify(current.startingPalette))) throw new Error('Editing cannot replace the original theme baseline');
  const saved = validateCustomTheme({ ...theme, revision: (current?.revision ?? 0) + 1 });
  const customThemes = [...loaded.state.customThemes.filter((item) => item.id !== saved.id), saved];
  return saveThemeState({ ...loaded.state, selectedId: saved.id, customThemes }, loaded.state.revision);
}

export const persistDeleteCustomTheme = (id: string, expectedRevision: number): Promise<SavedThemeState> =>
  themeWrite(() => writeDeleteCustomTheme(id, expectedRevision));

async function writeDeleteCustomTheme(id: string, expectedRevision: number): Promise<SavedThemeState> {
  const loaded = await loadedForWrite();
  const current = loaded.state.customThemes.find((item) => item.id === id);
  if (!current || current.revision !== expectedRevision) throw new Error('This theme changed or was deleted in another window');
  return saveThemeState({ ...loaded.state, selectedId: loaded.state.selectedId === id ? defaultShellThemeId : loaded.state.selectedId,
    customThemes: loaded.state.customThemes.filter((item) => item.id !== id) }, loaded.state.revision);
}

/** Select a built-in or saved theme (selection is part of the same envelope). */
export const persistThemeSelection = (selectedId: string): Promise<SavedThemeState> =>
  themeWrite(() => writeThemeSelection(selectedId));

async function writeThemeSelection(selectedId: string): Promise<SavedThemeState> {
  const loaded = await loadedForWrite();
  if (loaded.readOnly) throw new Error(loaded.error ?? 'Theme storage unavailable');
  const next = loaded.state.customThemes.some((theme) => theme.id === selectedId) ? selectedId : normalizeShellThemeId(selectedId);
  if (next === loaded.state.selectedId && !loaded.initial) return loaded.state;
  return saveThemeState({ ...loaded.state, selectedId: next }, loaded.state.revision);
}
