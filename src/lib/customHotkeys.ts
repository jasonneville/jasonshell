import { invoke } from '../ipc/invoke.js';
import { IPC_COMMANDS } from '../ipc/commands.js';
import type { CustomHotkey, HotkeyActionTargets, ShellActionKind } from '../ipc/bindings.js';
import type { StandardHotkeySettings } from './settings';
import { HOTKEY_ACTION_NAMES, HOTKEY_ACTIONS, isCanonicalHotkey } from './standardHotkeys.js';

export type { CustomHotkey, HotkeyActionTargets };

/** Includes the voice command binding. Mirrors `MAX_CUSTOM_HOTKEYS` in Rust, which re-checks every rule here. */
export const MAX_CUSTOM_HOTKEYS = 16;
/** Chords Windows or text editing owns (mirror of the Rust list). */
export const RESERVED_BINDINGS: readonly string[] = ['Ctrl+A', 'Ctrl+C', 'Ctrl+V', 'Ctrl+X', 'Ctrl+Y', 'Ctrl+Z', 'Alt+Space'];
export const VOICE_COMMAND_ACTION = 'toggleVoiceCommand' satisfies ShellActionKind;

export type HotkeyTargetKind = 'none' | 'quickCommand' | 'volume' | 'mute' | 'theme' | 'snap' | 'folder';

type BindableAction = { action: ShellActionKind; label: string; target: HotkeyTargetKind };

/** Actions a generic custom row can run. Voice has its own row; dictation is a standard shortcut. */
export const CUSTOM_HOTKEY_ACTIONS: readonly BindableAction[] = [
  { action: 'showSearch', label: 'Open Search', target: 'none' },
  { action: 'toggleTerminal', label: 'Open Terminal', target: 'none' },
  { action: 'toggleStackBrowser', label: 'Open Stack Browser', target: 'none' },
  { action: 'toggleQuickCommands', label: 'Open Quick Commands', target: 'none' },
  { action: 'showPreferences', label: 'Open Settings', target: 'none' },
  { action: 'showProcessManager', label: 'Open Process Manager', target: 'none' },
  { action: 'startSnip', label: 'Start screen snip', target: 'none' },
  { action: 'runQuickCommand', label: 'Run Quick Command', target: 'quickCommand' },
  { action: 'stopQuickCommand', label: 'Stop Quick Command', target: 'quickCommand' },
  { action: 'setVolume', label: 'Set volume', target: 'volume' },
  { action: 'setMute', label: 'Mute or unmute', target: 'mute' },
  { action: 'setTheme', label: 'Switch theme', target: 'theme' },
  { action: 'snapWindow', label: 'Snap window', target: 'snap' },
  { action: 'openStack', label: 'Open folder in Stack Browser', target: 'folder' }
];

export const MUTE_TARGETS = [
  { value: 'on', label: 'Mute' },
  { value: 'off', label: 'Unmute' },
  { value: 'toggle', label: 'Toggle mute' }
] as const;

export function customHotkeyTargetKind(action: string): HotkeyTargetKind {
  return CUSTOM_HOTKEY_ACTIONS.find((candidate) => candidate.action === action)?.target ?? 'none';
}

/** The target a row starts with when its action changes: null when the action takes none, '' when the user must choose. */
export function defaultCustomHotkeyTarget(kind: HotkeyTargetKind): string | null {
  if (kind === 'none') return null;
  if (kind === 'volume') return '50';
  return kind === 'mute' ? 'toggle' : '';
}

/** Whole numbers are stored canonically ("07" is "7"); anything else stays as typed so the draft can refuse it. */
export function canonicalVolumeText(text: string): string {
  return /^\d{1,3}$/.test(text) ? String(Number(text)) : text;
}

const MAX_FOLDER_LENGTH = 260;
const RESERVED_FOLDER_NAME = /^(?:con|prn|aux|nul|com[1-9]|lpt[1-9])\s*(?:\..*)?$/i;

/** Mirrors the Rust text rules; Rust also requires the folder to exist when the shortcut runs. */
export function isLocalFolderPath(path: string): boolean {
  if (path.length > MAX_FOLDER_LENGTH || !/^[A-Za-z]:\\[^<>:"|?*/\u0000-\u001f\u007f-\u009f]*$/.test(path)) return false;
  const components = path.slice(3).replace(/\\$/, '').split('\\');
  if (components.length === 1 && components[0] === '') return true;
  return components.every((name) => name !== '' && !/[. ]$/.test(name) && !RESERVED_FOLDER_NAME.test(name));
}

export function createCustomHotkeyId(existing: readonly CustomHotkey[]): string {
  for (;;) {
    const random = Array.from(crypto.getRandomValues(new Uint32Array(2)), (part) => part.toString(36)).join('');
    const id = `hk-${random}`;
    if (!existing.some((entry) => entry.id === id)) return id;
  }
}

export const isVoiceHotkey = (entry: Pick<CustomHotkey, 'action'>): boolean => entry.action === VOICE_COMMAND_ACTION;

/** Generic rows first, the voice binding last, so row N is also position N in Rust's messages. */
export function orderCustomHotkeys(entries: readonly CustomHotkey[]): CustomHotkey[] {
  return [...entries.filter((entry) => !isVoiceHotkey(entry)), ...entries.filter(isVoiceHotkey)];
}

export function customHotkeyName(entries: readonly CustomHotkey[], id: string): string {
  const ordered = orderCustomHotkeys(entries);
  const index = ordered.findIndex((entry) => entry.id === id);
  if (index < 0) return 'custom shortcut';
  return isVoiceHotkey(ordered[index]) ? 'Voice command' : `custom shortcut ${index + 1}`;
}

export function reservedHotkeyMessage(binding: string): string {
  return RESERVED_BINDINGS.includes(binding) ? `${binding} is reserved by Windows. Choose another shortcut.` : '';
}

/** `conflict` is worth showing while editing; `incomplete` only once the user tries to save. */
export type CustomHotkeyDraftError = { ids: string[]; kind: 'conflict' | 'incomplete'; message: string };

function targetIssue(entry: CustomHotkey, name: string): string {
  const target = entry.target?.trim() ?? '';
  switch (customHotkeyTargetKind(entry.action)) {
    case 'quickCommand': return target ? '' : `Choose a Quick Command for ${name}.`;
    case 'theme': return target ? '' : `Choose a theme for ${name}.`;
    case 'snap': return target ? '' : `Choose a window position for ${name}.`;
    case 'mute': return MUTE_TARGETS.some(({ value }) => value === target) ? '' : `Choose mute, unmute or toggle for ${name}.`;
    case 'volume': return /^(?:0|[1-9]\d?|100)$/.test(target) ? '' : `Enter a whole-number volume from 0 to 100 for ${name}.`;
    case 'folder': return isLocalFolderPath(target) ? '' : `Enter a local folder path for ${name}, such as C:\\Projects. Network and device paths are not supported.`;
    default: return '';
  }
}

/** The first rule the draft breaks. */
export function customHotkeyDraftError(standard: StandardHotkeySettings, custom: readonly CustomHotkey[]): CustomHotkeyDraftError | null {
  const entries = orderCustomHotkeys(custom);
  const name = (entry: CustomHotkey) => customHotkeyName(entries, entry.id);
  const conflict = (ids: string[], message: string): CustomHotkeyDraftError => ({ ids, kind: 'conflict', message });

  if (entries.length > MAX_CUSTOM_HOTKEYS) return conflict([], `Keep at most ${MAX_CUSTOM_HOTKEYS} custom shortcuts. Remove one before saving.`);
  for (const [index, entry] of entries.entries()) {
    if (!entry.binding) continue;
    if (!isCanonicalHotkey(entry.binding)) return conflict([entry.id], `Invalid shortcut for ${name(entry)}. Use Ctrl or Alt with a letter, number, Space, or Backquote.`);
    const reserved = reservedHotkeyMessage(entry.binding);
    if (reserved) return conflict([entry.id], reserved);
    const owner = HOTKEY_ACTIONS.find((action) => standard[action] === entry.binding);
    if (owner) return conflict([entry.id], `Duplicate shortcut: ${entry.binding} is assigned to ${HOTKEY_ACTION_NAMES[owner]} and ${name(entry)}. Change either shortcut before saving.`);
    const other = entries.slice(index + 1).find((candidate) => candidate.binding === entry.binding);
    if (other) return conflict([entry.id, other.id], `Duplicate shortcut: ${entry.binding} is assigned to ${name(entry)} and ${name(other)}. Change either shortcut before saving.`);
  }
  for (const entry of entries) {
    if (!entry.binding) return { ids: [entry.id], kind: 'incomplete', message: `Choose a shortcut for ${name(entry)}.` };
    const message = targetIssue(entry, name(entry));
    if (message) return { ids: [entry.id], kind: 'incomplete', message };
  }
  return null;
}

/** What Save sends: display order with the voice binding last, targets trimmed. */
export function customHotkeysForSave(custom: readonly CustomHotkey[]): CustomHotkey[] {
  return orderCustomHotkeys(custom).map(({ id, binding, action, target }) => ({ id, binding, action, target: target === null ? null : target.trim() }));
}

export function listHotkeyActionTargets(): Promise<HotkeyActionTargets> {
  return invoke(IPC_COMMANDS.listHotkeyActionTargets);
}
