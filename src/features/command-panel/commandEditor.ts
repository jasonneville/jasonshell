import {
  QUICK_COMMAND_ORDER_VERSION,
  formatQuickCommandArgsTextarea,
  formatQuickCommandCommandsTextarea,
  nextDuplicateQuickCommandLabel,
  parseQuickCommandArgsTextarea,
  parseQuickCommandCommandsTextarea,
  type QuickCommandEntry,
  type QuickCommandMode,
  type QuickCommandRunHistoryEntry
} from '../../lib/quickCommands';

export type CommandEditorModel = {
  id: string | null;
  label: string;
  mode: QuickCommandMode;
  targetPath: string;
  cwd: string;
  artifactLocation: string;
  argsText: string;
  commandsText: string;
};

export type SettingsSnapshot = {
  orderVersion: typeof QUICK_COMMAND_ORDER_VERSION;
  entries: QuickCommandEntry[];
  history: QuickCommandRunHistoryEntry[];
  listWidth: number;
};

export const DEFAULT_LIST_WIDTH = 180;

export function blankEditor(): CommandEditorModel {
  return { id: null, label: '', mode: 'direct', targetPath: '', cwd: '', artifactLocation: '', argsText: '', commandsText: '' };
}

export function editorForEntry(entry: QuickCommandEntry): CommandEditorModel {
  return {
    id: entry.id,
    label: entry.label,
    mode: entry.mode,
    targetPath: entry.targetPath,
    cwd: entry.cwd ?? '',
    artifactLocation: entry.artifactLocation ?? '',
    argsText: formatQuickCommandArgsTextarea(entry.args),
    commandsText: formatQuickCommandCommandsTextarea(entry.commands)
  };
}

/** A new, unsaved command prefilled from `entry` with a unique "copy" label. */
export function duplicateEditorFor(entry: QuickCommandEntry, existingLabels: readonly string[]): CommandEditorModel {
  return { ...editorForEntry(entry), id: null, label: nextDuplicateQuickCommandLabel(entry.label, [...existingLabels]) };
}

export function validateEditor(editor: CommandEditorModel): string[] {
  const errors: string[] = [];
  if (!editor.label.trim()) errors.push('Label is required.');
  if (editor.mode === 'direct' && !editor.targetPath.trim()) errors.push('Program is required.');
  if (editor.mode === 'commandBlock' && parseQuickCommandCommandsTextarea(editor.commandsText).length === 0) errors.push('Add at least one command.');
  if (editor.argsText.split(/\r?\n/u).some((line) => line.length > 0 && !line.trim())) errors.push('Arguments must not include whitespace-only lines.');
  return errors;
}

export function entryFromEditor(editor: CommandEditorModel, id: string): QuickCommandEntry {
  return {
    id,
    label: editor.label.trim(),
    mode: editor.mode,
    targetPath: editor.mode === 'direct' ? editor.targetPath.trim() : '',
    cwd: editor.cwd.trim() ? editor.cwd.trim() : null,
    artifactLocation: editor.artifactLocation.trim() ? editor.artifactLocation.trim() : null,
    args: editor.mode === 'direct' ? parseQuickCommandArgsTextarea(editor.argsText) : [],
    commands: editor.mode === 'commandBlock' ? parseQuickCommandCommandsTextarea(editor.commandsText) : []
  };
}

/** True when the editor differs from what is saved for it (or from a blank new command). */
export function editorIsDirty(editor: CommandEditorModel, entries: readonly QuickCommandEntry[]): boolean {
  const saved = entries.find((entry) => entry.id === editor.id);
  const baseline = saved ? editorForEntry(saved) : blankEditor();
  return (Object.keys(baseline) as Array<keyof CommandEditorModel>).some((key) => editor[key] !== baseline[key]);
}

export function cloneEntries(values: readonly QuickCommandEntry[]): QuickCommandEntry[] {
  return values.map((entry) => ({ ...entry, args: [...entry.args], commands: [...entry.commands] }));
}

export function cloneSettings(values: {
  entries: readonly QuickCommandEntry[];
  history: readonly QuickCommandRunHistoryEntry[];
  listWidth: number;
}): SettingsSnapshot {
  return { orderVersion: QUICK_COMMAND_ORDER_VERSION, entries: cloneEntries(values.entries), history: [...values.history], listWidth: values.listWidth };
}
