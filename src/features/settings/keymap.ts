export type KeymapScope = 'global' | 'custom' | 'terminal';

export interface ParsedBinding {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  key: string;
}

export interface KeymapInput {
  id: string;
  label: string;
  binding: string;
}

export interface KeymapBinding extends KeymapInput {
  scope: KeymapScope;
}

export interface KeyState {
  key: string;
  bindings: KeymapBinding[];
  reserved: boolean;
  conflict: boolean;
}

const KEY_PATTERN = /^([A-Z0-9]|Space|Backquote)$/;

/** Refused chords: standard clipboard/undo, Alt+Space, and terminal built-ins. */
const RESERVED_CHORDS: readonly string[] = ['Ctrl+A', 'Ctrl+C', 'Ctrl+V', 'Ctrl+X', 'Ctrl+Y', 'Ctrl+Z', 'Alt+Space', 'Ctrl+F', 'Ctrl+Shift+C'];

export function parseBinding(binding: unknown): ParsedBinding | null {
  if (typeof binding !== 'string') return null;
  const parts = binding.split('+');
  if (parts.length < 2) return null;
  const key = parts[parts.length - 1];
  if (!KEY_PATTERN.test(key)) return null;
  const mods = { ctrl: false, alt: false, shift: false };
  for (const part of parts.slice(0, -1)) {
    const name = part === 'Ctrl' ? 'ctrl' : part === 'Alt' ? 'alt' : part === 'Shift' ? 'shift' : null;
    if (!name || mods[name]) return null;
    mods[name] = true;
  }
  return { ...mods, key };
}

function chordId(parsed: ParsedBinding): string {
  return `${parsed.ctrl ? 'C' : ''}${parsed.alt ? 'A' : ''}${parsed.shift ? 'S' : ''}+${parsed.key}`;
}

const RESERVED_PARSED = RESERVED_CHORDS.map((chord) => parseBinding(chord) as ParsedBinding);
const RESERVED_IDS = new Set(RESERVED_PARSED.map(chordId));

export function isReservedChord(binding: unknown): boolean {
  const parsed = parseBinding(binding);
  return parsed !== null && RESERVED_IDS.has(chordId(parsed));
}

export function buildKeymap(scopes: Record<KeymapScope, readonly KeymapInput[]>): Map<string, KeyState> {
  const map = new Map<string, KeyState>();
  const entry = (key: string): KeyState => {
    let state = map.get(key);
    if (!state) {
      state = { key, bindings: [], reserved: false, conflict: false };
      map.set(key, state);
    }
    return state;
  };
  for (const parsed of RESERVED_PARSED) entry(parsed.key).reserved = true;
  for (const scope of ['global', 'custom', 'terminal'] as const) {
    for (const item of scopes[scope] ?? []) {
      const parsed = parseBinding(item.binding);
      if (!parsed) continue;
      const state = entry(parsed.key);
      state.bindings.push({ scope, id: item.id, label: item.label, binding: item.binding });
      const id = chordId(parsed);
      if (state.bindings.filter((b) => chordId(parseBinding(b.binding) as ParsedBinding) === id).length > 1) {
        state.conflict = true;
      }
    }
  }
  return map;
}
