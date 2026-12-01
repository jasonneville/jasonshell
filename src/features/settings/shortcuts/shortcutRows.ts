// Unified shortcut model for the Shortcuts page overview (contract §6.3): one row per global, custom and terminal
// binding, with the state the Keymap and List views filter on. Pure: callers pass in the controller state.
import { CUSTOM_HOTKEY_ACTIONS, isVoiceHotkey, MUTE_TARGETS, RESERVED_BINDINGS, type CustomHotkey, type HotkeyActionTargets } from '../../../lib/customHotkeys';
import { defaultStandardHotkeySettings, type StandardHotkeyAction, type StandardHotkeySettings } from '../../../lib/settings';
import { HOTKEY_ACTION_NAMES, HOTKEY_ACTIONS } from '../../../lib/standardHotkeys';
import {
  DEFAULT_TERMINAL_KEYBINDINGS,
  TERMINAL_KEYBINDING_DEFINITIONS,
  formatTerminalChord,
  validateTerminalChord,
  type TerminalKeybindings
} from '../../terminal/terminalKeybindings';
import { buildKeymap, parseBinding, type KeyState, type KeymapInput, type KeymapScope } from '../keymap';

export type ShortcutStatus = 'active' | 'conflict' | 'reserved' | 'inactive' | 'unset' | 'terminal';

export interface ShortcutRow {
  /** Unique across scopes. */
  uid: string;
  scope: KeymapScope;
  /** Keymap id: the standard action, the custom entry id, or the terminal keybinding id. */
  id: string;
  label: string;
  binding: string;
  display: string;
  /** Keyboard-map key the binding lands on (`K`, `1`, `Space`, `Backquote`), or null when it is not on the map. */
  key: string | null;
  modified: boolean;
  unsaved: boolean;
  status: ShortcutStatus;
  statusText: string;
  /** CSS selector of the editing control that owns this binding. */
  editor: string;
}

export interface ShortcutRowInput {
  draft: StandardHotkeySettings;
  saved: StandardHotkeySettings;
  customDraft: readonly CustomHotkey[];
  savedCustom: readonly CustomHotkey[];
  terminal: TerminalKeybindings;
  targets: HotkeyActionTargets | null;
  inactiveGlobal: ReadonlyMap<string, string>;
  inactiveCustom: (entry: CustomHotkey) => string;
}

export const SCOPE_LABELS: Record<KeymapScope, string> = { global: 'Global', custom: 'Custom', terminal: 'Terminal' };

/** Same chord whatever the modifier order; unparseable terminal chords (arrows, punctuation) compare as written. */
function chordKey(binding: string): string {
  const parsed = parseBinding(binding);
  if (!parsed) return binding;
  return `${parsed.ctrl ? 'C' : ''}${parsed.alt ? 'A' : ''}${parsed.shift ? 'S' : ''}+${parsed.key}`;
}

function customTargetLabel(entry: CustomHotkey, targets: HotkeyActionTargets | null): string {
  const target = entry.target ?? '';
  if (!target) return '';
  switch (entry.action) {
    case 'setVolume': return `${target}%`;
    case 'setMute': return MUTE_TARGETS.find((item) => item.value === target)?.label ?? target;
    case 'runQuickCommand': case 'stopQuickCommand': return targets?.quickCommands.find((item) => item.id === target)?.label ?? target;
    case 'setTheme': return targets?.themes.find((item) => item.id === target)?.label ?? target;
    case 'snapWindow': return targets?.snapActions.find((item) => item.id === target)?.label ?? target;
    default: return target;
  }
}

function customLabel(entry: CustomHotkey, targets: HotkeyActionTargets | null): string {
  if (isVoiceHotkey(entry)) return 'Voice command';
  const action = CUSTOM_HOTKEY_ACTIONS.find((candidate) => candidate.action === entry.action)?.label ?? entry.action;
  const target = customTargetLabel(entry, targets);
  return target ? `${action} · ${target}` : action;
}

/** Global and custom shortcuts refuse only the Windows set (the same list Save validates against). */
const WINDOWS_RESERVED = new Set(RESERVED_BINDINGS.map(chordKey));

/** Scope-aware: terminal rows follow the terminal's own rules (its reserved chords, AltGr, Meta), the rest the Windows set. */
function isReservedFor(scope: KeymapScope, binding: string): boolean {
  if (scope === 'terminal') return validateTerminalChord(binding) !== null;
  return WINDOWS_RESERVED.has(chordKey(binding));
}

const STATUS_TEXT: Record<ShortcutStatus, string> = {
  active: 'Active', conflict: 'Conflict', reserved: 'Reserved', inactive: 'Inactive', unset: 'Not set', terminal: 'Terminal focus'
};

export function buildShortcutRows(input: ShortcutRowInput): ShortcutRow[] {
  const defaults = defaultStandardHotkeySettings();
  type Draft = Omit<ShortcutRow, 'status' | 'statusText'> & { inactive: string };
  const drafts: Draft[] = [];

  for (const action of HOTKEY_ACTIONS) {
    const binding = input.draft[action];
    drafts.push({
      uid: `global:${action}`, scope: 'global', id: action, label: HOTKEY_ACTION_NAMES[action], binding, display: binding,
      key: parseBinding(binding)?.key ?? null,
      modified: binding !== defaults[action as StandardHotkeyAction],
      unsaved: binding !== input.saved[action],
      inactive: input.inactiveGlobal.get(action) ?? '',
      editor: `[data-hotkey-action="${action}"]`
    });
  }

  const savedCustom = new Map(input.savedCustom.map((entry) => [entry.id, JSON.stringify(entry)]));
  for (const entry of input.customDraft) {
    const binding = entry.binding ?? '';
    drafts.push({
      uid: `custom:${entry.id}`, scope: 'custom', id: entry.id, label: customLabel(entry, input.targets), binding, display: binding,
      key: parseBinding(binding)?.key ?? null,
      // Custom shortcuts do not exist by default, so every one is a change from the defaults.
      modified: true,
      unsaved: savedCustom.get(entry.id) !== JSON.stringify(entry),
      inactive: binding ? input.inactiveCustom(entry) : '',
      editor: isVoiceHotkey(entry) ? '[data-hotkey-target="voiceCommand"]' : `[data-hotkey-target="custom:${entry.id}"]`
    });
  }

  for (const { id, label } of TERMINAL_KEYBINDING_DEFINITIONS) {
    const binding = input.terminal[id] ?? '';
    drafts.push({
      uid: `terminal:${id}`, scope: 'terminal', id, label, binding, display: formatTerminalChord(binding),
      key: parseBinding(binding)?.key ?? null,
      modified: binding !== DEFAULT_TERMINAL_KEYBINDINGS[id],
      unsaved: false,
      inactive: '',
      editor: `[data-terminal-keybinding="${id}"]`
    });
  }

  const uses = new Map<string, number>();
  for (const row of drafts) if (row.binding) uses.set(chordKey(row.binding), (uses.get(chordKey(row.binding)) ?? 0) + 1);

  return drafts.map(({ inactive, ...row }) => {
    let status: ShortcutStatus;
    if (!row.binding) status = 'unset';
    else if ((uses.get(chordKey(row.binding)) ?? 0) > 1) status = 'conflict';
    else if (isReservedFor(row.scope, row.binding)) status = 'reserved';
    else if (inactive) status = 'inactive';
    else status = row.scope === 'terminal' ? 'terminal' : 'active';
    const statusText = status === 'inactive' ? `Inactive: ${inactive}` : STATUS_TEXT[status];
    return { ...row, status, statusText };
  });
}

/** Keymap input for the rows in scope. */
export function keymapScopes(rows: readonly ShortcutRow[]): Record<KeymapScope, KeymapInput[]> {
  const scopes: Record<KeymapScope, KeymapInput[]> = { global: [], custom: [], terminal: [] };
  for (const row of rows) scopes[row.scope].push({ id: row.id, label: row.label, binding: row.binding });
  return scopes;
}

/**
 * Keyboard-map state for the rows in view. Conflicts are computed over every row, so a cross-scope duplicate stays
 * flagged in a single-scope view; the scope filter only narrows which bindings each key lists.
 */
export function scopedKeymap(all: readonly ShortcutRow[], inView: readonly ShortcutRow[]): Map<string, KeyState> {
  const everything = buildKeymap(keymapScopes(all));
  if (inView.length === all.length) return everything;
  const shown = buildKeymap(keymapScopes(inView));
  const merged = new Map<string, KeyState>();
  for (const [key, state] of everything) {
    merged.set(key, { key, bindings: shown.get(key)?.bindings ?? [], reserved: state.reserved, conflict: state.conflict });
  }
  return merged;
}
