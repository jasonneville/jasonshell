// Pure helpers behind the Edit tab's declared-inputs UI: the validation summary model, quick fixes, placeholder
// usage, the placeholder picker's text edits and "Declare as an input" naming. Rules come from
// src/lib/quickCommandInputs.ts (the Rust mirror); nothing here decides what is valid.
import {
  QUICK_COMMAND_INPUT_NAME_MAX_CHARS,
  collectQuickCommandInputIssues,
  derivedEnvName,
  parsePlaceholders,
  type QuickCommandInputIssue
} from '../../lib/quickCommandInputs';
import { blankInputDraft, entryFromEditor, validateEditorFields, type CommandEditorModel, type InputDraft } from './commandEditor';

export type InputDraftField = 'name' | 'label' | 'kind' | 'required' | 'maxLength' | 'default' | 'env';

/** Element ids of the editor fields, so summary links and `aria-describedby` agree. */
export const EDITOR_FIELD_IDS = {
  label: 'command-edit-label',
  program: 'command-edit-program',
  lines: 'command-edit-lines',
  addInput: 'command-edit-add-input'
} as const;

export function inputFieldId(key: string, field: InputDraftField): string {
  return `command-input-${key}-${field}`;
}

export type QuickFix =
  | { kind: 'replace'; label: string; placeholder: string; replacement: string; consumeDollar?: boolean }
  | { kind: 'declare'; label: string; name: string };

export type EditorIssue = {
  key: string;
  /** What the summary and the inline message say. */
  message: string;
  /** The element the summary link focuses and whose `aria-describedby` names this issue. */
  fieldId: string;
  fixes: QuickFix[];
};

const INPUT_ISSUE_FIELD: Partial<Record<QuickCommandInputIssue['code'], InputDraftField>> = {
  'invalid-name': 'name',
  'duplicate-name': 'name',
  'invalid-label': 'label',
  'invalid-max-length': 'maxLength',
  'invalid-default': 'default',
  'invalid-env': 'env',
  'reserved-env': 'env',
  'duplicate-env': 'env'
};

function levenshtein(left: string, right: string): number {
  const row = Array.from({ length: right.length + 1 }, (_, index) => index);
  for (let i = 1; i <= left.length; i += 1) {
    let previous = row[0];
    row[0] = i;
    for (let j = 1; j <= right.length; j += 1) {
      const current = row[j];
      row[j] = Math.min(row[j] + 1, row[j - 1] + 1, previous + (left[i - 1] === right[j - 1] ? 0 : 1));
      previous = current;
    }
  }
  return row[right.length];
}

/** The declared text input closest to an unknown placeholder, when it is plausibly a typo. */
export function closestTextInput(name: string, drafts: readonly InputDraft[]): string | null {
  let best: { name: string; distance: number } | null = null;
  for (const draft of drafts) {
    if (draft.kind !== 'text' || !draft.name) continue;
    const distance = levenshtein(name, draft.name);
    if (!best || distance < best.distance) best = { name: draft.name, distance };
  }
  return best && best.distance <= Math.max(2, Math.ceil(name.length / 2)) ? best.name : null;
}

/** Every problem in the editor, editor fields first, each pointing at the field to fix. */
export function collectEditorIssues(editor: CommandEditorModel): EditorIssue[] {
  const issues: EditorIssue[] = validateEditorFields(editor).map((issue, index) => ({
    key: `editor-${index}`,
    message: issue.message,
    fieldId: EDITOR_FIELD_IDS[issue.field],
    fixes: []
  }));
  const entry = entryFromEditor(editor, editor.id ?? 'new');
  const linesName = editor.mode === 'direct' ? 'Arguments' : 'Commands';
  collectQuickCommandInputIssues(entry).forEach((issue, index) => {
    const key = `input-${index}`;
    if (issue.inputIndex !== undefined) {
      const draft = editor.inputs[issue.inputIndex];
      // A text input's variable is derived from its name, so a clash on it is fixed in Name.
      const field = issue.code === 'duplicate-env' && draft.kind === 'text' ? 'name' : INPUT_ISSUE_FIELD[issue.code] ?? 'name';
      const shown = draft.name.trim() ? ` “${draft.name.trim()}”` : '';
      issues.push({ key, message: `Input ${issue.inputIndex + 1}${shown}: ${issue.detail}`, fieldId: inputFieldId(draft.key, field), fixes: [] });
      return;
    }
    if (issue.code === 'too-many') {
      issues.push({ key, message: `Inputs: ${issue.detail}`, fieldId: EDITOR_FIELD_IDS.addInput, fixes: [] });
      return;
    }
    if (issue.code === 'target-placeholder') {
      issues.push({ key, message: `Program: ${issue.detail}`, fieldId: EDITOR_FIELD_IDS.program, fixes: [] });
      return;
    }
    const placeholder = issue.placeholder ?? '';
    const fixes: QuickFix[] = [];
    if (issue.code === 'unknown-placeholder') {
      const closest = closestTextInput(placeholder, editor.inputs);
      if (closest) fixes.push({ kind: 'replace', label: `Replace with {${closest}}`, placeholder, replacement: `{${closest}}` });
      if (/^[a-z_][a-z0-9_]*$/u.test(placeholder) && placeholder.length <= QUICK_COMMAND_INPUT_NAME_MAX_CHARS) fixes.push({ kind: 'declare', label: `Declare {${placeholder}}`, name: placeholder });
    } else if (issue.code === 'secret-placeholder') {
      const secret = editor.inputs.find((draft) => draft.kind === 'secret' && draft.name.trim() === placeholder);
      const env = secret?.env.trim() || derivedEnvName(placeholder);
      if (editor.mode === 'direct') {
        // Arguments are passed as-is, never shell-expanded, so ${env:...} would arrive literally: the program reads the
        // variable itself, and the placeholder just goes.
        fixes.push({ kind: 'replace', label: `Remove {${placeholder}}`, placeholder, replacement: '' });
        issues.push({ key, message: `${linesName}: secret input '${placeholder}' cannot be used as a placeholder; it reaches the program as the environment variable ${env}.`, fieldId: EDITOR_FIELD_IDS.lines, fixes });
        return;
      }
      // Block mode: a $ right before the placeholder is consumed, so ${token} never turns into $${env:...}.
      fixes.push({ kind: 'replace', label: `Use \${env:${env}}`, placeholder, replacement: `\${env:${env}}`, consumeDollar: true });
    }
    issues.push({ key, message: `${linesName}: ${issue.detail}`, fieldId: EDITOR_FIELD_IDS.lines, fixes });
  });
  return issues;
}

/** Issue messages grouped by the field they belong to, for `aria-describedby` and inline messages. */
export function issuesByField(issues: readonly EditorIssue[]): Map<string, EditorIssue[]> {
  const byField = new Map<string, EditorIssue[]>();
  for (const issue of issues) byField.set(issue.fieldId, [...(byField.get(issue.fieldId) ?? []), issue]);
  return byField;
}

type Span = { name: string; start: number; end: number };

/** Placeholder spans in raw text (`{name}`), skipping `{{` literal braces; offsets are UTF-16 indices. */
export function placeholderSpans(text: string): Span[] {
  const spans: Span[] = [];
  let index = 0;
  while (index < text.length) {
    if (text[index] !== '{') { index += 1; continue; }
    if (text[index + 1] === '{') { index += 2; continue; }
    const match = /^[A-Za-z_][A-Za-z0-9_]*\}/u.exec(text.slice(index + 1));
    if (match) {
      spans.push({ name: match[0].slice(0, -1), start: index, end: index + 1 + match[0].length });
      index += 1 + match[0].length;
    } else {
      index += 1;
    }
  }
  return spans;
}

/** Rewrite every `{placeholder}` occurrence (not `{{placeholder}`) to `replacement`, optionally eating a `$` before it. */
export function replacePlaceholder(text: string, placeholder: string, replacement: string, { consumeDollar = false }: { consumeDollar?: boolean } = {}): string {
  let result = '';
  let cursor = 0;
  for (const span of placeholderSpans(text)) {
    if (span.name !== placeholder) continue;
    const start = consumeDollar && span.start > cursor && text[span.start - 1] === '$' ? span.start - 1 : span.start;
    result += text.slice(cursor, start) + replacement;
    cursor = span.end;
  }
  return result + text.slice(cursor);
}

export type PlaceholderUse = { name: string; state: 'defined' | 'unknown' | 'unused' | 'secret' };
export type EnvOnlySecret = { name: string; env: string };

/** "Used in commands": each placeholder in the command text, plus declared text inputs no line uses. */
export function placeholderUsage(editor: CommandEditorModel): { uses: PlaceholderUse[]; envOnly: EnvOnlySecret[] } {
  const text = editor.mode === 'direct' ? editor.argsText : editor.commandsText;
  const used = [...new Set(parsePlaceholders(text))];
  const drafts = editor.inputs.filter((draft) => draft.name.trim());
  const uses: PlaceholderUse[] = used.map((name) => {
    const declared = drafts.find((draft) => draft.name.trim() === name);
    return { name, state: !declared ? 'unknown' : declared.kind === 'secret' ? 'secret' : 'defined' };
  });
  for (const draft of drafts) {
    const name = draft.name.trim();
    if (draft.kind === 'text' && !used.includes(name)) uses.push({ name, state: 'unused' });
  }
  const envOnly = drafts
    .filter((draft) => draft.kind === 'secret' && !used.includes(draft.name.trim()))
    .map((draft) => ({ name: draft.name.trim(), env: draft.env.trim() || derivedEnvName(draft.name.trim()) }));
  return { uses, envOnly };
}

/**
 * An input name from free prompt text: lowercase, runs of anything but `a-z0-9` become one `_`, no leading digit or
 * underscore, at most 32 characters, and different from every name in `taken`.
 */
export function slugInputName(prompt: string, taken: readonly string[]): string {
  const base = prompt.toLowerCase().replace(/[^a-z0-9]+/gu, '_').replace(/^[0-9_]+/u, '').slice(0, QUICK_COMMAND_INPUT_NAME_MAX_CHARS).replace(/_+$/u, '') || 'input';
  const used = new Set(taken);
  if (!used.has(base)) return base;
  for (let suffix = 2; ; suffix += 1) {
    const tail = `_${suffix}`;
    const candidate = `${base.slice(0, QUICK_COMMAND_INPUT_NAME_MAX_CHARS - tail.length).replace(/_+$/u, '')}${tail}`;
    if (!used.has(candidate)) return candidate;
  }
}

/** The row "Declare as an input" adds for a runtime prompt; the script itself is never touched. */
export function draftFromPrompt(prompt: { prompt: string; secret: boolean; maxLength: number }, taken: readonly string[]): InputDraft {
  const label = prompt.prompt.trim().replace(/[\s:?]+$/u, '').slice(0, 96).trim() || 'Input';
  return blankInputDraft({
    kind: prompt.secret ? 'secret' : 'text',
    name: slugInputName(label, taken),
    label,
    required: true,
    // The request's own limit, kept even at the 4096 maximum.
    maxLength: prompt.maxLength > 0 ? String(prompt.maxLength) : ''
  });
}
