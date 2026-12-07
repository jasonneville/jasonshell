/**
 * One-time seed of the Rust-owned UI state from this WebView's localStorage.
 *
 * Only a window that may write UI state (top bar, bottom bar, Settings) runs it,
 * and only for sections Rust does not have yet. Each section is validated with the
 * same normalizers the renderer always used; invalid or absent sections are left
 * out. Rust applies it per section, first writer wins, so running it twice (or
 * from two windows) changes nothing. The localStorage originals are never deleted:
 * they keep serving as the first-paint cache.
 */
import type { LocalMigration } from './uiState.js';
import { validateCustomTheme } from './themePalette.js';
import { normalizeShellPreferences, SHELL_PREFERENCES_STORAGE_KEY } from './shellPreferences.js';
import { loadLocalThemeCache, MAX_CUSTOM_THEMES, MAX_THEME_STORAGE_BYTES, SAVED_THEMES_STORAGE_KEY } from './themePersistence.js';
import { defaultShellThemeId, normalizeShellThemeId, SHELL_THEME_STORAGE_KEY } from './themes.js';
import { normalizeTopBarControlOrder } from './topBarControls.js';
import { FIRST_PAINT_KEYS, type StorageLike } from './uiState.js';

function browserStorage(): StorageLike | null {
  try {
    return typeof window === 'undefined' ? null : window.localStorage;
  } catch {
    return null;
  }
}

function readJson(storage: StorageLike, key: string): unknown {
  try {
    const raw = storage.getItem(key);
    return raw ? JSON.parse(raw) : undefined;
  } catch {
    return undefined;
  }
}

/** Mirrors the Rust caps so one oversized entry never makes the whole list unacceptable. */
const MAX_LAUNCHER_ENTRIES = 512;
const MAX_LAUNCHER_KEY_CHARS = 1024;

function stringList(value: unknown): string[] | null {
  return Array.isArray(value) && value.every((item) => typeof item === 'string' && item.length > 0)
    ? value as string[] : null;
}

/**
 * A saved-themes envelope that no longer validates as a whole (one bad record, too many) still
 * holds good themes: keep each valid one (unique ids, within the cap) and count the rest. Anything
 * that is not a version-1 envelope (unparsable, newer schema, oversized) is left entirely alone.
 */
function salvageThemes(storage: StorageLike): { value: object; skipped: number } | null {
  let parsed: unknown;
  try {
    const raw = storage.getItem(SAVED_THEMES_STORAGE_KEY);
    if (!raw || raw.length > MAX_THEME_STORAGE_BYTES) return null;
    parsed = JSON.parse(raw);
  } catch { return null; }
  const envelope = parsed as { version?: unknown; selectedId?: unknown; customThemes?: unknown } | null;
  if (!envelope || typeof envelope !== 'object' || envelope.version !== 1 || !Array.isArray(envelope.customThemes)) return null;
  const kept = [];
  const seen = new Set<string>();
  for (const candidate of envelope.customThemes) {
    if (kept.length >= MAX_CUSTOM_THEMES) break;
    try {
      const theme = validateCustomTheme(candidate);
      if (seen.has(theme.id)) continue;
      seen.add(theme.id);
      kept.push(theme);
    } catch { /* skipped, counted below */ }
  }
  const selectedId = kept.some((theme) => theme.id === envelope.selectedId) ? envelope.selectedId : normalizeShellThemeId(envelope.selectedId);
  return { value: { version: 1, revision: 'migrated', selectedId, customThemes: kept }, skipped: envelope.customThemes.length - kept.length };
}

const MAX_USAGE_KEYS = 1000;
const MAX_USAGE_KEY_CHARS = 256;
const MAX_USAGE_COUNT = 1_000_000;

/** The legacy `{key: count}` map as the versioned section: bad entries dropped, counts clamped, heaviest 1000 kept. */
function salvageUsage(raw: unknown): { version: 1; counts: Record<string, number> } | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const entries: Array<[string, number]> = [];
  for (const [key, count] of Object.entries(raw)) {
    if (key.length === 0 || [...key].length > MAX_USAGE_KEY_CHARS) continue;
    if (typeof count !== 'number' || !Number.isInteger(count) || count < 1) continue;
    entries.push([key, Math.min(count, MAX_USAGE_COUNT)]);
  }
  if (entries.length === 0) return null;
  entries.sort((a, b) => b[1] - a[1]);
  return { version: 1, counts: Object.fromEntries(entries.slice(0, MAX_USAGE_KEYS)) };
}

function clampInt(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, Math.round(value)));
}

/** The legacy `{width, height}` rounded and clamped into the range Rust accepts. */
function salvagePanel(raw: unknown): { version: 1; width: number; height: number } | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const { width, height } = raw as { width?: unknown; height?: unknown };
  if (typeof width !== 'number' || typeof height !== 'number' || !Number.isFinite(width) || !Number.isFinite(height)) return null;
  return { version: 1, width: clampInt(width, 420, 1200), height: clampInt(height, 320, 900) };
}

export function collectLocalMigration(storage: StorageLike | null = browserStorage()): LocalMigration | null {
  if (!storage) return null;
  const request: LocalMigration = { preferences: null, themes: null, launcherOrder: null, controlOrder: null, searchUsage: null, searchPanel: null };
  let any = false;

  const preferences = readJson(storage, SHELL_PREFERENCES_STORAGE_KEY);
  if (preferences && typeof preferences === 'object' && !Array.isArray(preferences)) {
    request.preferences = normalizeShellPreferences(preferences);
    any = true;
  }

  const themes = loadLocalThemeCache(storage);
  if (!themes.readOnly && !themes.initial) {
    request.themes = { ...themes.state, revision: 'migrated' };
    any = true;
  } else if (themes.readOnly) {
    const salvaged = salvageThemes(storage);
    if (salvaged) {
      request.themes = salvaged.value;
      any = true;
      if (salvaged.skipped > 0) {
        request.notes = { themes: `${salvaged.skipped} saved theme${salvaged.skipped === 1 ? '' : 's'} from the old browser storage could not be carried over and ${salvaged.skipped === 1 ? 'was' : 'were'} skipped; the original data was kept as a backup.` };
      }
    }
  } else {
    // Only the legacy selected-theme key exists.
    const legacy = storage.getItem(SHELL_THEME_STORAGE_KEY);
    if (legacy && themes.state.selectedId !== defaultShellThemeId) {
      request.themes = { version: 1, revision: 'migrated', selectedId: themes.state.selectedId, customThemes: [] };
      any = true;
    }
  }

  const launchers = stringList(readJson(storage, FIRST_PAINT_KEYS.launcherOrder));
  if (launchers?.length) {
    const usable = launchers.filter((key) => key.length <= MAX_LAUNCHER_KEY_CHARS).slice(0, MAX_LAUNCHER_ENTRIES);
    if (usable.length) {
      request.launcherOrder = usable;
      any = true;
    }
  }
  const controlsRaw = storage.getItem(FIRST_PAINT_KEYS.controlOrder);
  if (controlsRaw && stringList(readJson(storage, FIRST_PAINT_KEYS.controlOrder))) {
    request.controlOrder = normalizeTopBarControlOrder(controlsRaw);
    any = true;
  }
  const usage = salvageUsage(readJson(storage, FIRST_PAINT_KEYS.searchUsage));
  if (usage) {
    request.searchUsage = usage;
    any = true;
  }
  const panel = salvagePanel(readJson(storage, FIRST_PAINT_KEYS.searchPanel));
  if (panel) {
    request.searchPanel = panel;
    any = true;
  }
  return any ? request : null;
}
