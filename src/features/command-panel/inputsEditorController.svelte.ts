import { flushSync } from 'svelte';
import { QUICK_COMMAND_INPUTS_MAX } from '../../lib/quickCommandInputs';
import type { QuickCommandEntry, QuickCommandPendingInputRequest } from '../../lib/quickCommands';
import { blankInputDraft, type CommandEditorModel, type InputDraft } from './commandEditor';
import { EDITOR_FIELD_IDS, collectEditorIssues, draftFromPrompt, inputFieldId, replacePlaceholder, type InputDraftField, type QuickFix } from './inputsEditor';

export type InputsEditorHost = {
  editor(): CommandEditorModel;
  updateEditor(patch: Partial<CommandEditorModel>): void;
  announce(message: string): void;
  panelElement(): HTMLElement | undefined;
  entries(): readonly QuickCommandEntry[];
  pendingRequest(): QuickCommandPendingInputRequest | null;
  /** The editor holds this saved command (not a new draft). */
  isEditing(id: string): boolean;
  /** Run `proceed` now, or after the unsaved-changes dialog. */
  requestNavigation(proceed: () => void): void;
  select(entry: QuickCommandEntry): void;
  showEditTab(): void;
};

const LIMIT_MESSAGE = `A command can declare at most ${QUICK_COMMAND_INPUTS_MAX} inputs.`;

/**
 * The Edit tab's declared inputs: rows with Undo, quick fixes, "Declare as an input", and the validation summary
 * (an alert only when a save is refused; later edits update it quietly until the next refusal).
 */
export class InputsEditorController {
  /** A save was refused: the summary and the inline field errors show (and follow edits) until it passes. */
  validationVisible = $state(false);
  /** The last removed input row, restorable with Undo at the same position. */
  undo = $state.raw<{ draft: InputDraft; index: number } | null>(null);
  summaryElement = $state<HTMLDivElement | null>(null);
  /** The editor as it was at the last refused save; the summary is an alert only while nothing has changed since. */
  #refusedEditor = $state.raw<CommandEditorModel | null>(null);

  /** Every problem in the editor (the Rust-mirrored input rules included), each pointing at its field. */
  readonly issues = $derived.by(() => collectEditorIssues(this.#host.editor()));
  /** What the summary and the fields show: nothing until a save is refused. */
  readonly shownIssues = $derived(this.validationVisible ? this.issues : []);
  readonly summaryIsAlert = $derived.by(() => this.#refusedEditor !== null && this.#refusedEditor === this.#host.editor());

  readonly #host: InputsEditorHost;

  constructor(host: InputsEditorHost) {
    this.#host = host;
  }

  /** Forget the summary and Undo (another draft, a discard or a successful save). */
  reset() {
    this.validationVisible = false;
    this.#refusedEditor = null;
    this.undo = null;
  }

  /** A save attempt: true (and the summary takes focus as an alert) when problems block it. */
  refuseSave(): boolean {
    if (!this.issues.length) {
      this.validationVisible = false;
      this.#refusedEditor = null;
      return false;
    }
    this.validationVisible = true;
    this.#refusedEditor = this.#host.editor();
    flushSync();
    this.summaryElement?.focus();
    return true;
  }

  #inputs(): InputDraft[] {
    return this.#host.editor().inputs;
  }

  #focusById(id: string) {
    flushSync();
    document.getElementById(id)?.focus();
  }

  /** Append a text input row and focus its Name field. */
  add = () => {
    if (this.#inputs().length >= QUICK_COMMAND_INPUTS_MAX) { this.#host.announce(LIMIT_MESSAGE); return; }
    const draft = blankInputDraft();
    this.#host.updateEditor({ inputs: [...this.#inputs(), draft] });
    this.#focusById(inputFieldId(draft.key, 'name'));
  };

  update = (key: string, patch: Partial<Omit<InputDraft, 'key'>>) => {
    this.#host.updateEditor({ inputs: this.#inputs().map((draft) => draft.key === key ? { ...draft, ...patch } : draft) });
  };

  remove = (key: string) => {
    const inputs = this.#inputs();
    const index = inputs.findIndex((draft) => draft.key === key);
    if (index < 0) return;
    const draft = inputs[index];
    this.#host.updateEditor({ inputs: inputs.filter((item) => item.key !== key) });
    this.undo = { draft, index };
    this.#host.announce(`Removed input ${draft.name.trim() || index + 1}. Undo is available.`);
    // Keep the keyboard in the section: the next row's Remove, else the previous one's, else Undo.
    flushSync();
    const left = this.#inputs();
    const next = left[index] ?? left[index - 1];
    const target = next ? document.getElementById(`command-input-${next.key}-remove`) : this.#host.panelElement()?.querySelector<HTMLButtonElement>('.command-inputs-undo button');
    target?.focus();
  };

  undoRemove = () => {
    const undo = this.undo;
    if (!undo) return;
    const inputs = [...this.#inputs()];
    inputs.splice(Math.min(undo.index, inputs.length), 0, undo.draft);
    this.undo = null;
    this.#host.updateEditor({ inputs });
    this.#host.announce(`Restored input ${undo.draft.name.trim() || undo.index + 1}`);
    this.#focusById(inputFieldId(undo.draft.key, 'name'));
  };

  /** Summary link: focus the field a problem points at. */
  focusIssueField = (fieldId: string) => {
    this.#focusById(fieldId);
  };

  applyQuickFix = (fix: QuickFix) => {
    if (fix.kind === 'declare') {
      if (this.#inputs().length >= QUICK_COMMAND_INPUTS_MAX) { this.#host.announce(LIMIT_MESSAGE); return; }
      const draft = blankInputDraft({ name: fix.name });
      this.#host.updateEditor({ inputs: [...this.#inputs(), draft] });
      this.#focusById(inputFieldId(draft.key, 'label'));
      return;
    }
    const editor = this.#host.editor();
    const field = editor.mode === 'direct' ? 'argsText' : 'commandsText';
    this.#host.updateEditor({ [field]: replacePlaceholder(editor[field], fix.placeholder, fix.replacement, { consumeDollar: fix.consumeDollar }) });
    this.#host.announce(fix.replacement ? `Replaced {${fix.placeholder}} with ${fix.replacement}` : `Removed {${fix.placeholder}}`);
    this.#focusById(EDITOR_FIELD_IDS.lines);
  };

  /**
   * "Declare as an input" on a runtime prompt: open Edit for the prompting command with a prefilled row. The script is
   * never changed (it has to read the variable itself) and nothing is saved.
   */
  declarePrompt = () => {
    const pending = this.#host.pendingRequest();
    const entry = pending ? this.#host.entries().find((item) => item.id === pending.commandId) : undefined;
    if (!pending || !entry) return;
    const editing = this.#host.isEditing(entry.id);
    if ((editing ? this.#inputs() : entry.inputs ?? []).length >= QUICK_COMMAND_INPUTS_MAX) { this.#host.announce(LIMIT_MESSAGE); return; }
    const add = () => {
      const draft = draftFromPrompt(pending, this.#inputs().map((item) => item.name.trim()));
      this.#host.showEditTab();
      this.#host.updateEditor({ inputs: [...this.#inputs(), draft] });
      this.#focusById(inputFieldId(draft.key, 'name'));
    };
    if (editing) add();
    else this.#host.requestNavigation(() => { this.#host.select(entry); add(); });
  };

  /** The `aria-describedby` ids and invalid state for one editor field. */
  fieldIssueState(fieldId: string): { invalid: boolean; describedBy: string | undefined } {
    const shown = this.shownIssues.some((issue) => issue.fieldId === fieldId);
    return { invalid: shown, describedBy: shown ? `${fieldId}-issues` : undefined };
  }

  inputFieldIssue(key: string, field: InputDraftField) {
    return this.fieldIssueState(inputFieldId(key, field));
  }
}
