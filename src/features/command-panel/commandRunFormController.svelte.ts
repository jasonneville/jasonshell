import { flushSync } from 'svelte';
import { SvelteSet } from 'svelte/reactivity';
import { getQuickCommandInputMemory, type QuickCommandEntry, type QuickCommandInput, type QuickCommandInputValue } from '../../lib/quickCommands';
import { QUICK_COMMAND_INPUT_DEFAULT_MAX_LENGTH } from '../../lib/quickCommandInputs';

/** What opened the form; Cancel returns focus there. */
export type RunFormOrigin = 'row' | 'editor' | 'notification' | 'banner';

export type RunFormHost = {
  isDisposed(): boolean;
  /** The form is about to show for `entry`: select it and show Output. False aborts (a draft got in the way). */
  onOpened(entry: QuickCommandEntry): boolean;
  /** Start the run; resolves to null once started, else the error text. */
  run(entry: QuickCommandEntry, inputs: QuickCommandInputValue[]): Promise<string | null>;
  /** The form closed without running. */
  onCancelled(entry: QuickCommandEntry, origin: RunFormOrigin, invoker: HTMLElement | null): void;
  /** The run started and the form closed. */
  onSubmitted(entry: QuickCommandEntry): void;
};

export const RUN_FORM_FOCUSABLE = 'input:not([disabled]), button:not([disabled]), textarea, select, [tabindex]:not([tabindex="-1"])';

export function inputMaxLength(input: QuickCommandInput): number {
  return input.maxLength ?? QUICK_COMMAND_INPUT_DEFAULT_MAX_LENGTH;
}

export function runFormFieldId(name: string): string {
  return `command-run-input-${name}`;
}

const charCount = (value: string) => Array.from(value).length;
const clip = (value: string, max: number) => Array.from(value).slice(0, max).join('');

/**
 * The pre-run form: prefill (session values, then Rust's remembered text values, then defaults; secrets never),
 * client checks that mirror Rust's (required, maxLength, single line), one submission at a time, and secrets dropped
 * from state after a submit, a cancel or a failed run.
 */
export class CommandRunFormController {
  current = $state.raw<{ entry: QuickCommandEntry; origin: RunFormOrigin } | null>(null);
  values = $state<Record<string, string>>({});
  errors = $state<Record<string, string>>({});
  readonly revealed = new SvelteSet<string>();
  submitting = $state(false);
  submitError = $state('');
  dialogElement = $state<HTMLDivElement | null>(null);

  /** The last submitted text values per command, for "Run again with new values" in this session. Never secrets. */
  readonly #lastSubmitted = new Map<string, Record<string, string>>();
  #openToken = 0;
  /** The control that opened the form, for Cancel. */
  #invoker: HTMLElement | null = null;
  readonly #host: RunFormHost;

  constructor(host: RunFormHost) {
    this.#host = host;
  }

  get isOpen(): boolean {
    return this.current !== null;
  }

  /** Read remembered values, prefill, show the form and focus the first empty required field (else the first). */
  async open(entry: QuickCommandEntry, origin: RunFormOrigin, { useLastSubmitted = false, invoker = null }: { useLastSubmitted?: boolean; invoker?: HTMLElement | null } = {}) {
    const inputs = entry.inputs ?? [];
    if (!inputs.length) return;
    const token = ++this.#openToken;
    let remembered: { name: string; value: string }[] = [];
    try {
      remembered = await getQuickCommandInputMemory(entry.id);
    } catch {
      remembered = [];
    }
    if (token !== this.#openToken || this.#host.isDisposed() || !this.#host.onOpened(entry)) return;
    const last = useLastSubmitted ? this.#lastSubmitted.get(entry.id) : undefined;
    const values: Record<string, string> = {};
    for (const input of inputs) {
      if (input.kind === 'secret') { values[input.name] = ''; continue; }
      const memory = remembered.find((item) => item.name === input.name)?.value;
      values[input.name] = clip(last?.[input.name] ?? memory ?? input.default ?? '', inputMaxLength(input));
    }
    this.values = values;
    this.errors = {};
    this.revealed.clear();
    this.submitError = '';
    this.submitting = false;
    this.#invoker = invoker;
    this.current = { entry, origin };
    flushSync();
    const firstEmptyRequired = inputs.find((input) => input.required && !values[input.name].trim());
    this.#focusField((firstEmptyRequired ?? inputs[0]).name);
  }

  #focusField(name: string) {
    this.dialogElement?.querySelector<HTMLInputElement>(`[data-input-name="${CSS.escape(name)}"]`)?.focus();
  }

  setValue(input: QuickCommandInput, value: string) {
    this.values[input.name] = clip(value, inputMaxLength(input));
    if (this.errors[input.name]) {
      const next = { ...this.errors };
      delete next[input.name];
      this.errors = next;
    }
  }

  counter(input: QuickCommandInput): string {
    return `${charCount(this.values[input.name] ?? '')}/${inputMaxLength(input)}`;
  }

  toggleReveal(name: string) {
    if (this.revealed.has(name)) this.revealed.delete(name);
    else this.revealed.add(name);
  }

  #validate(inputs: readonly QuickCommandInput[]): Record<string, string> {
    const errors: Record<string, string> = {};
    for (const input of inputs) {
      const value = this.values[input.name] ?? '';
      if (input.required && !value.trim()) errors[input.name] = `${input.label} is required.`;
      else if (charCount(value) > inputMaxLength(input)) errors[input.name] = `${input.label} must be at most ${inputMaxLength(input)} characters.`;
      // Same rule as Rust `char::is_control` (Unicode Cc), for text and secret alike; never echoes the value.
      else if (/\p{Cc}/u.test(value)) errors[input.name] = `${input.label} must not contain control characters or line breaks.`;
    }
    return errors;
  }

  /** Drop typed secrets and reveal state (after a failed run, or when the panel is hidden); text values stay. */
  clearSecrets() {
    const entry = this.current?.entry;
    for (const input of entry?.inputs ?? []) if (input.kind === 'secret') this.values[input.name] = '';
    this.revealed.clear();
  }

  submit = async () => {
    const current = this.current;
    if (!current || this.submitting) return;
    const inputs = current.entry.inputs ?? [];
    const errors = this.#validate(inputs);
    this.errors = errors;
    const firstInvalid = inputs.find((input) => errors[input.name]);
    if (firstInvalid) {
      flushSync();
      this.#focusField(firstInvalid.name);
      return;
    }
    // Every declared input, in declared order; empty optionals travel as "" so Rust sees them all.
    const payload = inputs.map((input) => ({ name: input.name, value: this.values[input.name] ?? '' }));
    this.submitting = true;
    this.submitError = '';
    let error: string | null;
    try {
      error = await this.#host.run(current.entry, payload);
    } finally {
      this.submitting = false;
    }
    if (this.#host.isDisposed() || this.current !== current) return;
    if (error !== null) {
      this.clearSecrets();
      this.submitError = error;
      flushSync();
      const firstEmptyRequired = inputs.find((input) => input.required && !(this.values[input.name] ?? '').trim());
      this.#focusField((firstEmptyRequired ?? inputs[0]).name);
      return;
    }
    this.#lastSubmitted.set(current.entry.id, Object.fromEntries(inputs.filter((input) => input.kind === 'text').map((input) => [input.name, this.values[input.name] ?? ''])));
    this.#close();
    this.#host.onSubmitted(current.entry);
  };

  cancel = () => {
    const current = this.current;
    // While the run is being submitted the form stays: its outcome (or error) lands here.
    if (!current || this.submitting) return;
    const invoker = this.#invoker;
    this.#close();
    this.#host.onCancelled(current.entry, current.origin, invoker);
  };

  /** Close without running and without moving focus (another navigation took over). */
  dismiss() {
    if (this.current) this.#close();
  }

  #close() {
    ++this.#openToken;
    this.current = null;
    this.values = {};
    this.errors = {};
    this.revealed.clear();
    this.submitError = '';
    this.#invoker = null;
  }

  /** Esc cancels, Ctrl+Enter runs, Tab and Shift+Tab wrap inside the form. */
  handleKeydown = (event: KeyboardEvent) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      this.cancel();
      return;
    }
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey) {
      event.preventDefault();
      event.stopPropagation();
      void this.submit();
      return;
    }
    if (event.key === 'Tab' && !event.ctrlKey && !event.altKey && !event.metaKey) {
      const stops = [...(this.dialogElement?.querySelectorAll<HTMLElement>(RUN_FORM_FOCUSABLE) ?? [])].filter((node) => !node.hidden);
      if (!stops.length) return;
      event.preventDefault();
      event.stopPropagation();
      const index = stops.indexOf(document.activeElement as HTMLElement);
      const step = event.shiftKey ? -1 : 1;
      const next = index < 0 ? (event.shiftKey ? stops.length - 1 : 0) : (index + step + stops.length) % stops.length;
      stops[next].focus();
    }
  };
}

