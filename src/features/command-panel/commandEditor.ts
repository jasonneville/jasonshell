import {
  QUICK_COMMAND_ORDER_VERSION,
  formatQuickCommandArgsTextarea,
  formatQuickCommandCommandsTextarea,
  nextDuplicateQuickCommandLabel,
  parseQuickCommandArgsTextarea,
  parseQuickCommandCommandsTextarea,
  type QuickCommandEntry,
  type QuickCommandInput,
  type QuickCommandMode,
  type QuickCommandRunHistoryEntry
} from '../../lib/quickCommands';
import { trimLabel } from '../../lib/quickCommandInputs';

/** One declared input as the editor holds it: every field is text so half-typed values survive. */
export type InputDraft = {
  /** Stable identity for keyed rows and field ids; not part of the saved shape or the dirty check. */
  key: string;
  kind: 'text' | 'secret';
  name: string;
  label: string;
  required: boolean;
  maxLength: string;
  /** Text inputs only (kept while the kind is switched so switching back restores it). */
  default: string;
  /** Secret inputs only. */
  env: string;
};

export type CommandEditorModel = {
  id: string | null;
  label: string;
  mode: QuickCommandMode;
  targetPath: string;
  cwd: string;
  artifactLocation: string;
  argsText: string;
  commandsText: string;
  inputs: InputDraft[];
};

export type SettingsSnapshot = {
  orderVersion: typeof QUICK_COMMAND_ORDER_VERSION;
  entries: QuickCommandEntry[];
  history: QuickCommandRunHistoryEntry[];
  listWidth: number;
};

/** Where an editor-level problem points: the field it is about. */
export type EditorField = 'label' | 'program' | 'lines';
export type EditorFieldIssue = { field: EditorField; message: string };

export const DEFAULT_LIST_WIDTH = 180;

let draftCounter = 0;
export function newInputKey(): string {
  draftCounter += 1;
  return `input-${draftCounter}`;
}

export function blankInputDraft(patch: Partial<InputDraft> = {}): InputDraft {
  return { key: newInputKey(), kind: 'text', name: '', label: '', required: false, maxLength: '', default: '', env: '', ...patch };
}

export function draftFromInput(input: QuickCommandInput, key = newInputKey()): InputDraft {
  return {
    key,
    kind: input.kind,
    name: input.name,
    label: input.label,
    required: input.required,
    maxLength: input.maxLength === undefined ? '' : String(input.maxLength),
    default: input.kind === 'text' ? input.default ?? '' : '',
    env: input.kind === 'secret' ? input.env ?? '' : ''
  };
}

/** The stored shape of a draft: absent optionals are omitted, never empty strings or undefined. */
export function inputFromDraft(draft: InputDraft): QuickCommandInput {
  const maxLengthText = draft.maxLength.trim();
  const maxLength = maxLengthText === '' ? undefined : Number(maxLengthText);
  const base = { name: draft.name.trim(), label: trimLabel(draft.label), required: draft.required, ...(maxLength === undefined ? {} : { maxLength }) };
  if (draft.kind === 'text') return { kind: 'text', ...base, ...(draft.default === '' ? {} : { default: draft.default }) };
  const env = draft.env.trim();
  return { kind: 'secret', ...base, ...(env === '' ? {} : { env }) };
}

export function blankEditor(): CommandEditorModel {
  return { id: null, label: '', mode: 'direct', targetPath: '', cwd: '', artifactLocation: '', argsText: '', commandsText: '', inputs: [] };
}

/** The editor for a saved entry. `keepKeys` reuses row keys by position so re-baselining after a save keeps focus. */
export function editorForEntry(entry: QuickCommandEntry, keepKeys: readonly InputDraft[] = []): CommandEditorModel {
  return {
    id: entry.id,
    label: entry.label,
    mode: entry.mode,
    targetPath: entry.targetPath,
    cwd: entry.cwd ?? '',
    artifactLocation: entry.artifactLocation ?? '',
    argsText: formatQuickCommandArgsTextarea(entry.args),
    commandsText: formatQuickCommandCommandsTextarea(entry.commands),
    inputs: (entry.inputs ?? []).map((input, index) => draftFromInput(input, keepKeys[index]?.key))
  };
}

/** A new, unsaved command prefilled from `entry` with a unique "copy" label. */
export function duplicateEditorFor(entry: QuickCommandEntry, existingLabels: readonly string[]): CommandEditorModel {
  return { ...editorForEntry(entry), id: null, label: nextDuplicateQuickCommandLabel(entry.label, [...existingLabels]) };
}

export function validateEditorFields(editor: CommandEditorModel): EditorFieldIssue[] {
  const issues: EditorFieldIssue[] = [];
  if (!editor.label.trim()) issues.push({ field: 'label', message: 'Label is required.' });
  if (editor.mode === 'direct' && !editor.targetPath.trim()) issues.push({ field: 'program', message: 'Program is required.' });
  if (editor.mode === 'commandBlock' && parseQuickCommandCommandsTextarea(editor.commandsText).length === 0) issues.push({ field: 'lines', message: 'Add at least one command.' });
  if (editor.mode === 'direct' && editor.argsText.split(/\r?\n/u).some((line) => line.length > 0 && !line.trim())) issues.push({ field: 'lines', message: 'Arguments must not include whitespace-only lines.' });
  return issues;
}

export function validateEditor(editor: CommandEditorModel): string[] {
  return validateEditorFields(editor).map((issue) => issue.message);
}

export function entryFromEditor(editor: CommandEditorModel, id: string): QuickCommandEntry {
  const inputs = editor.inputs.map(inputFromDraft);
  return {
    id,
    label: editor.label.trim(),
    mode: editor.mode,
    targetPath: editor.mode === 'direct' ? editor.targetPath.trim() : '',
    cwd: editor.cwd.trim() ? editor.cwd.trim() : null,
    artifactLocation: editor.artifactLocation.trim() ? editor.artifactLocation.trim() : null,
    args: editor.mode === 'direct' ? parseQuickCommandArgsTextarea(editor.argsText) : [],
    commands: editor.mode === 'commandBlock' ? parseQuickCommandCommandsTextarea(editor.commandsText) : [],
    ...(inputs.length > 0 ? { inputs } : {})
  };
}

function sameDrafts(left: readonly InputDraft[], right: readonly InputDraft[]): boolean {
  if (left.length !== right.length) return false;
  return left.every((draft, index) => {
    const other = right[index];
    return draft.kind === other.kind && draft.name === other.name && draft.label === other.label && draft.required === other.required
      && draft.maxLength === other.maxLength && draft.default === other.default && draft.env === other.env;
  });
}

/** True when the editor differs from what is saved for it (or from a blank new command). */
export function editorIsDirty(editor: CommandEditorModel, entries: readonly QuickCommandEntry[]): boolean {
  const saved = entries.find((entry) => entry.id === editor.id);
  const baseline = saved ? editorForEntry(saved) : blankEditor();
  return (Object.keys(baseline) as Array<keyof CommandEditorModel>).some((key) =>
    key === 'inputs' ? !sameDrafts(editor.inputs, baseline.inputs) : editor[key] !== baseline[key]
  );
}

export function cloneEntries(values: readonly QuickCommandEntry[]): QuickCommandEntry[] {
  return values.map((entry) => ({
    ...entry,
    args: [...entry.args],
    commands: [...entry.commands],
    ...(entry.inputs ? { inputs: entry.inputs.map((input) => ({ ...input })) } : {})
  }));
}

export function cloneSettings(values: {
  entries: readonly QuickCommandEntry[];
  history: readonly QuickCommandRunHistoryEntry[];
  listWidth: number;
}): SettingsSnapshot {
  return { orderVersion: QUICK_COMMAND_ORDER_VERSION, entries: cloneEntries(values.entries), history: [...values.history], listWidth: values.listWidth };
}
