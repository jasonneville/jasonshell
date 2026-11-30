/** Customizable terminal pane keybindings: pure chord parsing, validation and normalization (no Svelte). */

export type TerminalKeybindingId =
  | 'splitRight'
  | 'splitDown'
  | 'closePane'
  | 'focusPaneLeft'
  | 'focusPaneRight'
  | 'focusPaneUp'
  | 'focusPaneDown'
  | 'previousCommand'
  | 'nextCommand';

export type TerminalKeybindings = Record<TerminalKeybindingId, string>;

export const TERMINAL_KEYBINDING_DEFINITIONS: readonly { id: TerminalKeybindingId; label: string }[] = [
  { id: 'splitRight', label: 'Split pane right' },
  { id: 'splitDown', label: 'Split pane down' },
  { id: 'closePane', label: 'Close pane' },
  { id: 'focusPaneLeft', label: 'Focus pane left' },
  { id: 'focusPaneRight', label: 'Focus pane right' },
  { id: 'focusPaneUp', label: 'Focus pane up' },
  { id: 'focusPaneDown', label: 'Focus pane down' },
  { id: 'previousCommand', label: 'Previous command' },
  { id: 'nextCommand', label: 'Next command' }
];

export const DEFAULT_TERMINAL_KEYBINDINGS: TerminalKeybindings = Object.freeze({
  splitRight: 'Alt+Shift+=',
  splitDown: 'Alt+Shift+-',
  closePane: 'Ctrl+Shift+W',
  focusPaneLeft: 'Alt+ArrowLeft',
  focusPaneRight: 'Alt+ArrowRight',
  focusPaneUp: 'Alt+ArrowUp',
  focusPaneDown: 'Alt+ArrowDown',
  previousCommand: 'Ctrl+ArrowUp',
  nextCommand: 'Ctrl+ArrowDown'
});

const RESERVED_CHORDS: ReadonlySet<string> = new Set([
  'Ctrl+C', 'Ctrl+V', 'Ctrl+F', 'Ctrl+Shift+C', 'Ctrl+=', 'Ctrl+-', 'Ctrl+0', 'Ctrl+Shift+='
]);

const MODIFIER_CODES = new Set([
  'ShiftLeft', 'ShiftRight', 'ControlLeft', 'ControlRight', 'AltLeft', 'AltRight', 'MetaLeft', 'MetaRight', 'OSLeft', 'OSRight'
]);
const MODIFIER_KEYS = new Set(['Shift', 'Control', 'Alt', 'Meta', 'AltGraph', 'OS']);

const PUNCTUATION_CODES: Record<string, string> = {
  Equal: '=', Minus: '-', BracketLeft: '[', BracketRight: ']', Backslash: '\\', Semicolon: ';',
  Quote: "'", Comma: ',', Period: '.', Slash: '/', Backquote: '`'
};
const PUNCTUATION_CHARS = new Set(Object.values(PUNCTUATION_CODES));
const NAMED_KEYS = [
  'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End', 'PageUp', 'PageDown', 'Insert', 'Delete',
  'Backspace', 'Tab', 'Enter', 'Space', 'Escape'
];
const NAMED_KEY_LOOKUP = new Map(NAMED_KEYS.map((name) => [name.toLowerCase(), name]));

const ARROW_GLYPHS: Record<string, string> = { ArrowUp: '↑', ArrowDown: '↓', ArrowLeft: '←', ArrowRight: '→' };

function keyFromCode(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (code in PUNCTUATION_CODES) return PUNCTUATION_CODES[code];
  if (NAMED_KEY_LOOKUP.has(code.toLowerCase()) && NAMED_KEYS.includes(code)) return code;
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
  return null;
}

function buildChord(ctrl: boolean, alt: boolean, shift: boolean, meta: boolean, key: string): string {
  return [ctrl ? 'Ctrl' : '', alt ? 'Alt' : '', shift ? 'Shift' : '', meta ? 'Meta' : '', key].filter(Boolean).join('+');
}

/** Canonical chord for a keydown (key taken from event.code so Shift does not change it), or null for a bare modifier. */
export function chordFromKeyboardEvent(
  event: Pick<KeyboardEvent, 'code' | 'key' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey'>
): string | null {
  if (MODIFIER_CODES.has(event.code) || MODIFIER_KEYS.has(event.key)) return null;
  let key = keyFromCode(event.code);
  if (!key && event.key.length === 1) {
    key = event.key === ' ' ? 'Space' : event.key.toUpperCase();
  }
  if (!key) return null;
  return buildChord(event.ctrlKey, event.altKey, event.shiftKey, event.metaKey, key);
}

function canonicalKeyToken(token: string): string | null {
  if (token.length === 1) {
    if (/[a-zA-Z]/.test(token)) return token.toUpperCase();
    if (/[0-9]/.test(token) || PUNCTUATION_CHARS.has(token) || token === '+') return token;
    return null;
  }
  const named = NAMED_KEY_LOOKUP.get(token.toLowerCase());
  if (named) return named;
  const fn = /^f([1-9]|1[0-9]|2[0-4])$/i.exec(token);
  return fn ? `F${fn[1]}` : null;
}

/** Parse/canonicalize a user string ('ctrl+shift+w' -> 'Ctrl+Shift+W'); null when invalid. */
export function canonicalizeTerminalChord(value: string): string | null {
  if (typeof value !== 'string') return null;
  let text = value.trim();
  let plusKey = false;
  if (text.endsWith('++')) {
    plusKey = true;
    text = text.slice(0, -1);
  }
  const tokens = text.split('+').map((token) => token.trim());
  if (plusKey) tokens[tokens.length - 1] = '+';
  let ctrl = false;
  let alt = false;
  let shift = false;
  let meta = false;
  let key: string | null = null;
  for (const token of tokens) {
    if (!token) return null;
    const lower = token.toLowerCase();
    if (lower === 'ctrl' || lower === 'control') ctrl = true;
    else if (lower === 'alt' || lower === 'option') alt = true;
    else if (lower === 'shift') shift = true;
    else if (lower === 'meta' || lower === 'cmd' || lower === 'win') meta = true;
    else {
      if (key) return null;
      key = canonicalKeyToken(token);
      if (!key) return null;
    }
  }
  if (!key) return null;
  return buildChord(ctrl, alt, shift, meta, key);
}

/** Returns null when the chord is usable, else a short human message. */
export function validateTerminalChord(chord: string): string | null {
  const canonical = canonicalizeTerminalChord(chord);
  if (!canonical) return 'Press one key together with Ctrl or Alt.';
  const parts = canonical.split('+');
  if (parts.includes('Meta')) return 'The Meta/Windows key is not supported.';
  if (parts.includes('Ctrl') && parts.includes('Alt')) return 'Ctrl+Alt is reserved for AltGr characters.';
  if (!parts.includes('Ctrl') && !parts.includes('Alt')) return 'Include Ctrl or Alt so typing keeps working.';
  if (RESERVED_CHORDS.has(canonical)) return `${formatTerminalChord(canonical)} is reserved by the terminal.`;
  return null;
}

/** Full map from stored overrides: valid overrides win, '' unbinds, invalid or colliding ones revert to the default. */
export function normalizeTerminalKeybindings(input: unknown): TerminalKeybindings {
  const result: TerminalKeybindings = { ...DEFAULT_TERMINAL_KEYBINDINGS };
  const source = input && typeof input === 'object' && !Array.isArray(input) ? (input as Record<string, unknown>) : {};
  const overrides = new Map<TerminalKeybindingId, string>();
  for (const { id } of TERMINAL_KEYBINDING_DEFINITIONS) {
    const raw = source[id];
    if (typeof raw !== 'string') continue;
    if (raw.trim() === '') {
      overrides.set(id, '');
      continue;
    }
    const canonical = canonicalizeTerminalChord(raw);
    if (canonical && validateTerminalChord(canonical) === null) overrides.set(id, canonical);
  }
  const used = new Set<string>();
  for (const { id } of TERMINAL_KEYBINDING_DEFINITIONS) {
    if (!overrides.has(id) && result[id]) used.add(result[id]);
  }
  for (const { id } of TERMINAL_KEYBINDING_DEFINITIONS) {
    const override = overrides.get(id);
    if (override === undefined) continue;
    if (override === '') {
      result[id] = '';
      continue;
    }
    const chosen = !used.has(override) ? override : !used.has(DEFAULT_TERMINAL_KEYBINDINGS[id]) ? DEFAULT_TERMINAL_KEYBINDINGS[id] : '';
    result[id] = chosen;
    if (chosen) used.add(chosen);
  }
  return result;
}

/** Only entries that differ from the defaults (what gets persisted). */
export function terminalKeybindingOverrides(bindings: TerminalKeybindings): Partial<TerminalKeybindings> {
  const overrides: Partial<TerminalKeybindings> = {};
  for (const { id } of TERMINAL_KEYBINDING_DEFINITIONS) {
    if (bindings[id] !== DEFAULT_TERMINAL_KEYBINDINGS[id]) overrides[id] = bindings[id];
  }
  return overrides;
}

export function terminalKeybindingForChord(bindings: TerminalKeybindings, chord: string | null): TerminalKeybindingId | null {
  if (!chord) return null;
  return TERMINAL_KEYBINDING_DEFINITIONS.find(({ id }) => bindings[id] === chord)?.id ?? null;
}

/** Display text for menus and tooltips; arrows become glyphs. */
export function formatTerminalChord(chord: string): string {
  if (!chord) return '';
  return chord.split('+').map((part, index, all) => (index === all.length - 1 ? (ARROW_GLYPHS[part] ?? part) : part)).join('+');
}
