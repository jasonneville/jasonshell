import {
  normalizeTerminalKeybindings,
  terminalKeybindingOverrides,
  type TerminalKeybindingId
} from '../features/terminal/terminalKeybindings.js';
import { isStaleError, uiState } from './uiState.js';

/** First-paint cache key; Rust owns the real value (see `uiState.ts`). */
export const SHELL_PREFERENCES_STORAGE_KEY = 'jasonshell.uiPreferences';

export type BuiltInShellFontId = 'shell-default' | 'open-sans' | 'google-sans' | 'google-sans-code' | 'segoe-ui' | 'inter' | 'aptos' | 'system' | 'cascadia';
export type ShellFontId = BuiltInShellFontId | string;
export type StackEditorFontId = 'google-sans-code' | 'cascadia-code' | 'cascadia-mono' | 'consolas' | 'monospace';

/** System backdrop behind panels: `on` also tries the experimental Windows 10 blur. */
export type ShellBackdropPreference = 'auto' | 'on' | 'off';

export interface ShellFontOption {
  id: ShellFontId;
  label: string;
  stack: string;
}

export interface ShellCustomFont {
  id: string;
  label: string;
  cssUrl: string;
  stack: string;
}

export interface ShellPreferences {
  fontId: ShellFontId;
  stackEditorFontId: StackEditorFontId;
  customFonts: ShellCustomFont[];
  dateFormat: string;
  use24HourTime: boolean;
  showSeconds: boolean;
  compactDensity: boolean;
  strongFocusRing: boolean;
  reducedTransparency: boolean;
  backdrop: ShellBackdropPreference;
  showSearchShortcutHint: boolean;
  /** xterm screenReaderMode: accessibility tree + live region for terminal output. Off by default. */
  terminalScreenReaderMode: boolean;
  /** Terminal pane keybinding overrides only (defaults live in terminalKeybindings.ts); '' = unbound. */
  terminalKeybindings: Partial<Record<TerminalKeybindingId, string>>;
  /** First-run tour (PRD-55, `features/onboarding/onboarding.ts`): the tour version completed or skipped, else null. */
  onboarding: ShellOnboardingPreference;
  /** Which system status widgets the top bar shows (PRD-34). */
  topBarWidgets: TopBarWidgetsPreference;
  /** Whether the top bar shows the system now-playing widget (PRD-33). On by default. */
  mediaWidget: boolean;
}

export interface TopBarWidgetsPreference {
  battery: boolean;
  network: boolean;
  cpu: boolean;
  memory: boolean;
  disk: boolean;
}

export const TOP_BAR_WIDGET_KEYS = ['battery', 'network', 'cpu', 'memory', 'disk'] as const;
export type TopBarWidgetKey = (typeof TOP_BAR_WIDGET_KEYS)[number];

const DEFAULT_TOP_BAR_WIDGETS: Readonly<TopBarWidgetsPreference> = { battery: true, network: true, cpu: true, memory: true, disk: false };

/** Each flag keeps its own default unless the stored value is a real boolean; unknown keys are dropped. */
export function normalizeTopBarWidgets(value: unknown): TopBarWidgetsPreference {
  const input = value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : {};
  const pick = (key: TopBarWidgetKey): boolean => (typeof input[key] === 'boolean' ? input[key] : DEFAULT_TOP_BAR_WIDGETS[key]);
  return { battery: pick('battery'), network: pick('network'), cpu: pick('cpu'), memory: pick('memory'), disk: pick('disk') };
}

export interface ShellOnboardingPreference {
  completedVersion: number | null;
}

export interface PreferenceStorageLike {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export interface PreferenceDocumentElementLike {
  dataset: Record<string, string | undefined>;
  style: {
    setProperty(name: string, value: string): void;
  };
}

export const SHELL_FONT_OPTIONS: readonly ShellFontOption[] = [
  {
    // The platform variable font where Windows has it, else the bundled variable font.
    id: 'shell-default',
    label: 'Default (Segoe UI Variable)',
    stack: "'Segoe UI Variable Text', 'Google Sans', 'Segoe UI', system-ui, sans-serif"
  },
  {
    id: 'open-sans',
    label: 'Open Sans',
    stack: "'Open Sans', 'Segoe UI Variable Text', 'Segoe UI', system-ui, sans-serif"
  },
  {
    id: 'google-sans',
    label: 'Google Sans',
    stack: "'Google Sans', 'Open Sans', 'Segoe UI Variable Text', 'Segoe UI', system-ui, sans-serif"
  },
  {
    id: 'google-sans-code',
    label: 'Google Sans Code',
    stack: "'Google Sans Code', 'Cascadia Code', 'Cascadia Mono', Consolas, 'Segoe UI Variable Text', 'Segoe UI', monospace"
  },
  {
    id: 'segoe-ui',
    label: 'Segoe UI',
    stack: "'Segoe UI Variable Text', 'Segoe UI', system-ui, sans-serif"
  },
  {
    id: 'inter',
    label: 'Inter',
    stack: "'Inter', 'Segoe UI Variable Text', 'Segoe UI', system-ui, sans-serif"
  },
  {
    id: 'aptos',
    label: 'Aptos',
    stack: "'Aptos', 'Segoe UI Variable Text', 'Segoe UI', system-ui, sans-serif"
  },
  {
    id: 'system',
    label: 'System UI',
    stack: "system-ui, -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif"
  },
  {
    id: 'cascadia',
    label: 'Cascadia UI',
    stack: "'Cascadia Code', 'Cascadia Mono', 'Segoe UI Variable Text', 'Segoe UI', monospace"
  }
] as const;

export const STACK_EDITOR_FONT_OPTIONS: readonly ShellFontOption[] = [
  { id: 'google-sans-code', label: 'Google Sans Code', stack: "'Google Sans Code', 'Cascadia Code', 'Cascadia Mono', Consolas, monospace" },
  { id: 'cascadia-code', label: 'Cascadia Code', stack: "'Cascadia Code', 'Cascadia Mono', Consolas, monospace" },
  { id: 'cascadia-mono', label: 'Cascadia Mono', stack: "'Cascadia Mono', Consolas, monospace" },
  { id: 'consolas', label: 'Consolas', stack: "Consolas, 'Cascadia Mono', monospace" },
  { id: 'monospace', label: 'Monospace', stack: 'monospace' }
] as const;

export const DEFAULT_DATE_FORMAT = 'EEE, MMM d';

export const defaultShellPreferences: ShellPreferences = {
  fontId: 'shell-default',
  stackEditorFontId: 'google-sans-code',
  customFonts: [],
  dateFormat: DEFAULT_DATE_FORMAT,
  use24HourTime: false,
  showSeconds: true,
  compactDensity: false,
  strongFocusRing: false,
  reducedTransparency: false,
  backdrop: 'auto',
  showSearchShortcutHint: true,
  terminalScreenReaderMode: false,
  terminalKeybindings: {},
  onboarding: { completedVersion: null },
  topBarWidgets: { ...DEFAULT_TOP_BAR_WIDGETS },
  mediaWidget: true
};

/** Keep a completed tour version that is an integer of at least 1; anything else reads as not completed. */
export function normalizeOnboardingPreference(value: unknown): ShellOnboardingPreference {
  const version = value && typeof value === 'object' && !Array.isArray(value) ? (value as { completedVersion?: unknown }).completedVersion : null;
  return { completedVersion: typeof version === 'number' && Number.isInteger(version) && version >= 1 ? version : null };
}

const FONT_IDS = new Set<string>(SHELL_FONT_OPTIONS.map((font) => font.id));
const STACK_EDITOR_FONT_IDS = new Set<string>(STACK_EDITOR_FONT_OPTIONS.map((font) => font.id));

export function shellFontOptions(customFonts: unknown = []): ShellFontOption[] {
  return [
    ...SHELL_FONT_OPTIONS.map((font) => ({ ...font })),
    ...normalizeCustomFonts(customFonts).map((font) => ({ ...font }))
  ];
}

export function shellFontById(value: unknown, customFonts: unknown = []): ShellFontOption {
  const id = typeof value === 'string' ? value : defaultShellPreferences.fontId;
  const customFont = normalizeCustomFonts(customFonts).find((font) => font.id === id);
  if (customFont) {
    return customFont;
  }
  const builtInId = FONT_IDS.has(id) ? (id as BuiltInShellFontId) : defaultShellPreferences.fontId;
  return SHELL_FONT_OPTIONS.find((font) => font.id === builtInId) ?? SHELL_FONT_OPTIONS[0];
}

export function stackEditorFontById(value: unknown): ShellFontOption {
  const id = typeof value === 'string' && STACK_EDITOR_FONT_IDS.has(value)
    ? value as StackEditorFontId
    : defaultShellPreferences.stackEditorFontId;
  return STACK_EDITOR_FONT_OPTIONS.find((font) => font.id === id) ?? STACK_EDITOR_FONT_OPTIONS[0];
}

export interface ParsedGoogleFontLink {
  id: string;
  label: string;
  cssUrl: string;
  stack: string;
}

const GOOGLE_FONTS_SITE_ORIGIN = 'https://fonts.google.com';
const GOOGLE_FONTS_CSS2_ORIGIN = 'https://fonts.googleapis.com';
const CUSTOM_FONT_LINK_DATA_ATTRIBUTE = 'data-jasonshell-custom-google-font';

export function normalizeDateFormat(value: unknown): string {
  if (typeof value !== 'string') {
    return DEFAULT_DATE_FORMAT;
  }
  const clean = value.replace(/[\u0000-\u001f\u007f]/gu, '').trim();
  return clean ? clean.slice(0, 64) : DEFAULT_DATE_FORMAT;
}

export function parseGoogleFontLink(value: unknown): ParsedGoogleFontLink | null {
  if (typeof value !== 'string') {
    return null;
  }
  const raw = value.trim();
  if (!raw || /[\u0000-\u001f\u007f\s]/u.test(raw)) {
    return null;
  }

  let url: URL;
  try {
    url = new URL(raw);
  } catch (_error) {
    return null;
  }

  if (url.protocol !== 'https:' || url.origin !== GOOGLE_FONTS_SITE_ORIGIN || url.username || url.password) {
    return null;
  }

  const familyParams = url.searchParams.getAll('family')
    .map((family) => normalizeGoogleFontFamilyParam(family))
    .filter((family): family is string => Boolean(family));
  const specimenFamily = parseSpecimenFamily(url.pathname);
  const families = familyParams.length > 0 ? familyParams : specimenFamily ? [specimenFamily] : [];
  if (families.length === 0) {
    return null;
  }

  const cssUrl = buildGoogleFontsCss2Url(families);
  const primaryFamilyName = familyNameFromParam(families[0]);
  return {
    id: customFontIdForCssUrl(cssUrl),
    label: primaryFamilyName,
    cssUrl,
    stack: `${quoteFontFamily(primaryFamilyName)}, 'Open Sans', 'Segoe UI Variable Text', 'Segoe UI', system-ui, sans-serif`
  };
}

/** Downloads the font into local app data (Rust); the default talks to the `install_custom_font` command. */
export type CustomFontInstaller = (cssUrl: string) => Promise<unknown>;

const installFontThroughIpc: CustomFontInstaller = async (cssUrl) => (await import('../ipc/customFonts.js')).installCustomFont(cssUrl);

/**
 * Installs the font locally first, then saves it as a preference: a rejected install rejects with its message and
 * saves nothing. An invalid link throws synchronously, before any install.
 */
export function installGoogleFontPreference(
  value: unknown,
  current: unknown = storedShellPreferences(),
  installFont: CustomFontInstaller = installFontThroughIpc
): Promise<ShellPreferences> {
  const parsed = parseGoogleFontLink(value);
  if (!parsed) {
    throw new Error('Paste a valid https://fonts.google.com font link.');
  }
  return installFont(parsed.cssUrl).then(() => {
    const preferences = normalizeShellPreferences(current);
    const existingIndex = preferences.customFonts.findIndex((font) => font.cssUrl === parsed.cssUrl || font.id === parsed.id);
    const customFonts = existingIndex >= 0
      ? preferences.customFonts.map((font, index) => index === existingIndex ? parsed : font)
      : [...preferences.customFonts, parsed];
    // Only the font fields: other preferences changed meanwhile must not be replayed from `current`.
    return patchShellPreferences({ customFonts, fontId: parsed.id });
  });
}

/** Installs each saved custom font (best effort, once): a failure is reported through `onError` and never stops the rest. */
export async function installSavedCustomFonts(
  customFonts: unknown,
  installFont: CustomFontInstaller = installFontThroughIpc,
  onError: (error: unknown) => void = () => undefined,
  onInstalled: (font: ShellCustomFont) => void = () => undefined
): Promise<void> {
  await Promise.all(normalizeCustomFonts(customFonts).map(async (font) => {
    try {
      await installFont(font.cssUrl);
      onInstalled(font);
    } catch (error) {
      onError(error);
    }
  }));
}

export function normalizeCustomFonts(value: unknown): ShellCustomFont[] {
  if (!Array.isArray(value)) {
    return [];
  }
  const seen = new Set<string>();
  const fonts: ShellCustomFont[] = [];
  for (const entry of value) {
    if (!entry || typeof entry !== 'object') {
      continue;
    }
    const input = entry as Partial<ShellCustomFont>;
    const cssUrl = normalizeGoogleFontsCss2Url(input.cssUrl);
    const label = normalizeFontLabel(input.label);
    if (!cssUrl || !label || seen.has(cssUrl)) {
      continue;
    }
    seen.add(cssUrl);
    const id = typeof input.id === 'string' && input.id.startsWith('google-font:')
      ? input.id.slice(0, 96)
      : customFontIdForCssUrl(cssUrl);
    fonts.push({
      id,
      label,
      cssUrl,
      stack: `${quoteFontFamily(label)}, 'Open Sans', 'Segoe UI Variable Text', 'Segoe UI', system-ui, sans-serif`
    });
    if (fonts.length >= 24) {
      break;
    }
  }
  return fonts;
}

export function injectCustomFontStylesheets(customFonts: unknown, documentLike: Document | null = browserDocument()): void {
  if (!documentLike || typeof documentLike.querySelectorAll !== 'function' || !documentLike.head) {
    return;
  }
  const fonts = normalizeCustomFonts(customFonts);
  // The DOM only ever sees the local href; legacy googleapis links and stale local links are removed.
  const wanted = new Set(fonts.map((font) => localFontCssHref(font.cssUrl)));
  const existing = Array.from(documentLike.querySelectorAll<HTMLLinkElement>(`link[${CUSTOM_FONT_LINK_DATA_ATTRIBUTE}]`));
  for (const link of existing) {
    const href = link.getAttribute(CUSTOM_FONT_LINK_DATA_ATTRIBUTE) ?? '';
    if (!wanted.has(href)) {
      link.remove();
    } else {
      wanted.delete(href);
    }
  }
  for (const href of wanted) {
    const link = documentLike.createElement('link');
    link.rel = 'stylesheet';
    link.href = href;
    link.setAttribute(CUSTOM_FONT_LINK_DATA_ATTRIBUTE, href);
    retryFailedFontLink(link, href);
    documentLike.head.appendChild(link);
  }
}

/** Waits before each reload of a local font stylesheet that failed to load (Rust may still be restoring it). */
export const CUSTOM_FONT_RETRY_DELAYS_MS: readonly number[] = [2_000, 10_000, 30_000];

/**
 * A font saved before it was stored locally 404s until Rust has downloaded it. Reload the link with a
 * cache-busting query a bounded number of times, then give up. The data attribute keeps the plain href, so
 * a retried link still counts as the wanted one.
 */
function retryFailedFontLink(link: HTMLLinkElement, baseHref: string): void {
  if (typeof link.addEventListener !== 'function') {
    return;
  }
  let attempt = 0;
  link.addEventListener('error', () => {
    if (attempt >= CUSTOM_FONT_RETRY_DELAYS_MS.length) {
      return;
    }
    const delay = CUSTOM_FONT_RETRY_DELAYS_MS[attempt];
    attempt += 1;
    const round = attempt;
    setTimeout(() => {
      // Removed meanwhile (font uninstalled or preferences changed): nothing to reload.
      if (link.isConnected === false) {
        return;
      }
      link.href = `${baseHref}?r=${round}`;
    }, delay);
  });
}

/** Reload one font's stylesheet link now (its files were just installed); a no-op without such a link. */
export function refreshCustomFontStylesheet(cssUrl: string, documentLike: Document | null = browserDocument()): void {
  if (!documentLike || typeof documentLike.querySelectorAll !== 'function') {
    return;
  }
  const href = localFontCssHref(cssUrl);
  for (const link of Array.from(documentLike.querySelectorAll<HTMLLinkElement>(`link[${CUSTOM_FONT_LINK_DATA_ATTRIBUTE}]`))) {
    if (link.getAttribute(CUSTOM_FONT_LINK_DATA_ATTRIBUTE) === href) {
      link.href = `${href}?r=${Date.now()}`;
    }
  }
}

/** `http://font.localhost/<id>/font.css` for a normalized css2 URL; `<id>` is the first 128 bits of SHA-256 (as in Rust). */
export function localFontCssHref(cssUrl: string): string {
  return `http://font.localhost/${sha256Hex(cssUrl).slice(0, 32)}/font.css`;
}

const SHA256_K = [
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2
];

/** Small synchronous SHA-256 over the UTF-8 bytes of `text` (lowercase hex). */
function sha256Hex(text: string): string {
  const message = new TextEncoder().encode(text);
  const paddedLength = (((message.length + 9 + 63) >> 6) << 6);
  const padded = new Uint8Array(paddedLength);
  padded.set(message);
  padded[message.length] = 0x80;
  const view = new DataView(padded.buffer);
  view.setUint32(paddedLength - 8, Math.floor((message.length * 8) / 0x100000000));
  view.setUint32(paddedLength - 4, (message.length * 8) >>> 0);
  const h = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
  const w = new Uint32Array(64);
  const rotr = (value: number, bits: number) => (value >>> bits) | (value << (32 - bits));
  for (let offset = 0; offset < paddedLength; offset += 64) {
    for (let i = 0; i < 16; i += 1) w[i] = view.getUint32(offset + i * 4);
    for (let i = 16; i < 64; i += 1) {
      const s0 = rotr(w[i - 15], 7) ^ rotr(w[i - 15], 18) ^ (w[i - 15] >>> 3);
      const s1 = rotr(w[i - 2], 17) ^ rotr(w[i - 2], 19) ^ (w[i - 2] >>> 10);
      w[i] = (w[i - 16] + s0 + w[i - 7] + s1) >>> 0;
    }
    let [a, b, c, d, e, f, g, hh] = h;
    for (let i = 0; i < 64; i += 1) {
      const t1 = (hh + (rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25)) + ((e & f) ^ (~e & g)) + SHA256_K[i] + w[i]) >>> 0;
      const t2 = ((rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22)) + ((a & b) ^ (a & c) ^ (b & c))) >>> 0;
      hh = g; g = f; f = e; e = (d + t1) >>> 0; d = c; c = b; b = a; a = (t1 + t2) >>> 0;
    }
    h[0] = (h[0] + a) >>> 0; h[1] = (h[1] + b) >>> 0; h[2] = (h[2] + c) >>> 0; h[3] = (h[3] + d) >>> 0;
    h[4] = (h[4] + e) >>> 0; h[5] = (h[5] + f) >>> 0; h[6] = (h[6] + g) >>> 0; h[7] = (h[7] + hh) >>> 0;
  }
  return h.map((word) => word.toString(16).padStart(8, '0')).join('');
}

export function normalizeShellPreferences(value: unknown): ShellPreferences {
  const input = value && typeof value === 'object' ? value as Partial<ShellPreferences> : {};
  const customFonts = normalizeCustomFonts(input.customFonts);
  return {
    fontId: shellFontById(input.fontId, customFonts).id,
    stackEditorFontId: stackEditorFontById(input.stackEditorFontId).id as StackEditorFontId,
    customFonts,
    dateFormat: normalizeDateFormat(input.dateFormat),
    use24HourTime: Boolean(input.use24HourTime),
    showSeconds: input.showSeconds === undefined ? defaultShellPreferences.showSeconds : Boolean(input.showSeconds),
    compactDensity: Boolean(input.compactDensity),
    strongFocusRing: Boolean(input.strongFocusRing),
    reducedTransparency: Boolean(input.reducedTransparency),
    backdrop: input.backdrop === 'on' || input.backdrop === 'off' ? input.backdrop : defaultShellPreferences.backdrop,
    showSearchShortcutHint: input.showSearchShortcutHint === undefined
      ? defaultShellPreferences.showSearchShortcutHint
      : Boolean(input.showSearchShortcutHint),
    terminalScreenReaderMode: input.terminalScreenReaderMode === true,
    terminalKeybindings: terminalKeybindingOverrides(normalizeTerminalKeybindings(input.terminalKeybindings)),
    onboarding: normalizeOnboardingPreference(input.onboarding),
    topBarWidgets: normalizeTopBarWidgets(input.topBarWidgets),
    mediaWidget: input.mediaWidget !== false
  };
}

/** Parse a localStorage copy (first-paint cache / migration source). */
export function storedShellPreferences(
  storage?: PreferenceStorageLike | null
): ShellPreferences {
  if (storage === undefined) {
    // Rust-confirmed preferences win; the cache only paints before the first load.
    const confirmed = uiState().section('preferences');
    if (confirmed?.value != null) return normalizeShellPreferences(confirmed.value);
    storage = uiState().firstPaintStorage();
  }
  try {
    const raw = storage?.getItem(SHELL_PREFERENCES_STORAGE_KEY);
    return normalizeShellPreferences(raw ? JSON.parse(raw) : defaultShellPreferences);
  } catch (_error) {
    return { ...defaultShellPreferences };
  }
}

export function getInitialShellPreferences(): ShellPreferences {
  return storedShellPreferences();
}

/** Paint preferences onto the document. Applying never persists or notifies. */
export function applyShellPreferences(
  value: unknown,
  options: { documentElement?: PreferenceDocumentElementLike | null } = {}
): ShellPreferences {
  const preferences = normalizeShellPreferences(value);
  const documentElement = options.documentElement ?? browserDocumentElement();
  if (documentElement) {
    documentElement.style.setProperty('--js-font-sans', shellFontById(preferences.fontId, preferences.customFonts).stack);
    documentElement.dataset.shellDensity = preferences.compactDensity ? 'compact' : undefined;
    documentElement.dataset.shellFocus = preferences.strongFocusRing ? 'strong' : undefined;
    documentElement.dataset.shellTransparency = preferences.reducedTransparency ? 'reduced' : undefined;
    if (preferences.backdrop === 'auto') delete documentElement.dataset.shellBackdrop;
    else documentElement.dataset.shellBackdrop = preferences.backdrop;
  }

  injectCustomFontStylesheets(preferences.customFonts);
  return preferences;
}

type Waiter = { resolve(value: ShellPreferences): void; reject(error: unknown): void };
let pendingPatch: Partial<ShellPreferences> = {};
let inflightPatch: Partial<ShellPreferences> = {};
let waiters: Waiter[] = [];
let draining = false;

/** Patches not yet confirmed (queued or being saved): UI state that must survive an arriving snapshot. */
export function overlayPendingShellPreferences(preferences: ShellPreferences): ShellPreferences {
  return normalizeShellPreferences({ ...preferences, ...inflightPatch, ...pendingPatch });
}

/** Apply `patch` to the newest Rust value, retrying a lost compare-and-swap on the reloaded value. */
async function saveMergedPatch(patch: Partial<ShellPreferences>): Promise<ShellPreferences> {
  const client = uiState();
  await client.whenSettled();
  if (!client.snapshot) await client.load();
  for (let attempt = 0; ; attempt += 1) {
    const stored = client.section('preferences');
    const base = stored?.value != null ? normalizeShellPreferences(stored.value) : storedShellPreferences();
    const next = normalizeShellPreferences({ ...base, ...patch });
    try {
      await client.save('preferences', next, stored?.revision ?? 0);
      return next;
    } catch (error) {
      if (attempt >= 2 || !isStaleError(error)) throw error;
      await client.load();
    }
  }
}

async function drainPreferencePatches(): Promise<void> {
  if (draining) return;
  draining = true;
  try {
    while (Object.keys(pendingPatch).length > 0) {
      const batch = waiters;
      inflightPatch = pendingPatch;
      pendingPatch = {};
      waiters = [];
      try {
        const saved = await saveMergedPatch(inflightPatch);
        for (const waiter of batch) waiter.resolve(saved);
      } catch (error) {
        for (const waiter of batch) waiter.reject(error);
      } finally {
        inflightPatch = {};
      }
    }
  } finally {
    draining = false;
  }
}

/**
 * Change some preferences. One lane per window: patches made while a save is in flight are
 * coalesced into the next one, and each save applies only its patch to the newest value Rust
 * holds (a lost compare-and-swap reloads and re-applies the patch, never a stale whole object),
 * so overlapping edits to different fields cannot undo each other.
 */
export function patchShellPreferences(patch: Partial<ShellPreferences>): Promise<ShellPreferences> {
  pendingPatch = { ...pendingPatch, ...patch };
  return new Promise<ShellPreferences>((resolve, reject) => {
    waiters.push({ resolve, reject });
    void drainPreferencePatches();
  });
}

/** Replace every preference (Reset, installing a font) through the same lane. */
export function setShellPreferences(value: unknown): Promise<ShellPreferences> {
  const next: Partial<ShellPreferences> = normalizeShellPreferences(value);
  // Tour completion is not a presentation preference: a replace that does not name it keeps the stored value.
  if (!(value && typeof value === 'object' && 'onboarding' in value)) delete next.onboarding;
  return patchShellPreferences(next);
}

/**
 * Apply preferences now from the cache, then on every accepted `preferences`
 * change. `onChange` fires once per change (and once at install).
 */
export function installShellPreferencesSync(onChange?: (preferences: ShellPreferences) => void): () => void {
  // `onChange` is optional: apply first, then notify (an optional call would skip the apply).
  const initial = applyShellPreferences(storedShellPreferences());
  onChange?.(initial);
  const stop = uiState().subscribe((snapshot, changed) => {
    if (changed.has('preferences') && snapshot.preferences.value != null) {
      const applied = applyShellPreferences(snapshot.preferences.value);
      onChange?.(applied);
    }
  });
  return stop;
}

/** Fires once per accepted preferences change, including the saving window. */
export function addShellPreferencesChangeListener(
  listener: (preferences: ShellPreferences) => void
): () => void {
  return uiState().subscribe((snapshot, changed) => {
    if (changed.has('preferences') && snapshot.preferences.value != null) {
      listener(normalizeShellPreferences(snapshot.preferences.value));
    }
  });
}

export function formatShellTime(date: Date, preferences: ShellPreferences): string {
  return new Intl.DateTimeFormat(undefined, {
    hour: 'numeric',
    hour12: preferences.use24HourTime ? false : undefined,
    minute: '2-digit',
    second: preferences.showSeconds ? '2-digit' : undefined
  }).format(date);
}

export function formatShellDate(date: Date, format: string): string {
  const normalizedFormat = normalizeDateFormat(format);
  const monthNames = monthNameParts(date);
  const weekdayNames = weekdayNameParts(date);
  const tokens: Record<string, string> = {
    yyyy: `${date.getFullYear()}`,
    yy: `${date.getFullYear()}`.slice(-2),
    MMMM: monthNames.long,
    MMM: monthNames.short,
    MM: pad2(date.getMonth() + 1),
    M: `${date.getMonth() + 1}`,
    dd: pad2(date.getDate()),
    d: `${date.getDate()}`,
    EEEE: weekdayNames.long,
    EEE: weekdayNames.short
  };
  return normalizedFormat.replace(/yyyy|yy|MMMM|MMM|MM|M|dd|d|EEEE|EEE/gu, (token) => tokens[token] ?? token);
}

function pad2(value: number): string {
  return `${value}`.padStart(2, '0');
}

function monthNameParts(date: Date): { short: string; long: string } {
  return {
    short: new Intl.DateTimeFormat(undefined, { month: 'short' }).format(date),
    long: new Intl.DateTimeFormat(undefined, { month: 'long' }).format(date)
  };
}

function weekdayNameParts(date: Date): { short: string; long: string } {
  return {
    short: new Intl.DateTimeFormat(undefined, { weekday: 'short' }).format(date),
    long: new Intl.DateTimeFormat(undefined, { weekday: 'long' }).format(date)
  };
}

function browserDocumentElement(): PreferenceDocumentElementLike | null {
  return typeof document === 'undefined' ? null : document.documentElement;
}

function browserDocument(): Document | null {
  return typeof document === 'undefined' ? null : document;
}

function parseSpecimenFamily(pathname: string): string | null {
  const match = /^\/specimen\/([^/?#]+)/u.exec(pathname);
  if (!match) {
    return null;
  }
  return normalizeGoogleFontFamilyParam(decodeURIComponent(match[1]));
}

function normalizeGoogleFontFamilyParam(value: unknown): string | null {
  if (typeof value !== 'string') {
    return null;
  }
  const clean = value.replace(/[\u0000-\u001f\u007f]/gu, '').trim().replace(/\s+/gu, '+');
  if (!clean || clean.length > 160 || !/^[A-Za-z0-9+ :;,._@-]+$/u.test(clean)) {
    return null;
  }
  return clean;
}

function buildGoogleFontsCss2Url(families: string[]): string {
  const params = new URLSearchParams();
  for (const family of families) {
    params.append('family', family);
  }
  params.set('display', 'swap');
  return `${GOOGLE_FONTS_CSS2_ORIGIN}/css2?${params.toString()}`;
}

function normalizeGoogleFontsCss2Url(value: unknown): string | null {
  if (typeof value !== 'string') {
    return null;
  }
  let url: URL;
  try {
    url = new URL(value);
  } catch (_error) {
    return null;
  }
  if (url.protocol !== 'https:' || url.origin !== GOOGLE_FONTS_CSS2_ORIGIN || url.pathname !== '/css2') {
    return null;
  }
  const families = url.searchParams.getAll('family')
    .map((family) => normalizeGoogleFontFamilyParam(family))
    .filter((family): family is string => Boolean(family));
  if (families.length === 0) {
    return null;
  }
  return buildGoogleFontsCss2Url(families);
}

function familyNameFromParam(value: string): string {
  return value.split(':', 1)[0].replace(/\+/gu, ' ').trim();
}

function normalizeFontLabel(value: unknown): string {
  if (typeof value !== 'string') {
    return '';
  }
  return value.replace(/[\u0000-\u001f\u007f]/gu, '').replace(/\s+/gu, ' ').trim().slice(0, 64);
}

function quoteFontFamily(value: string): string {
  return `'${value.replace(/['\\]/gu, '')}'`;
}

function customFontIdForCssUrl(cssUrl: string): string {
  let hash = 2166136261;
  for (let index = 0; index < cssUrl.length; index += 1) {
    hash ^= cssUrl.charCodeAt(index);
    hash = Math.imul(hash, 16777619);
  }
  return `google-font:${(hash >>> 0).toString(36)}`;
}
