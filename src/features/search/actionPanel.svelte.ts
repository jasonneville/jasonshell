import { commands } from '../../ipc/bindings.js';
import type {
  ListSearchResultActionsRequest,
  ResultActionDescriptor,
  ResultActionId,
  RunSearchResultActionResponse,
  SearchActionRequest
} from '../../ipc/bindings.js';
import { createLatest } from '../../lib/latest';

/** The row the panel is bound to: identity, never position. */
export type ActionPanelTarget = { resultId: string; recordKey: string; resultIndex: number; title: string };

export type ActionPanelDeps = {
  /** Sequence of the search whose rows are showing; read at every call, it moves when the same query runs again. */
  sequence(): number;
  /** False while an interim payload has not (yet) supplied the bound row again. */
  available(): boolean;
  /** Relay the request to the top bar and wait for Rust's answer. */
  run(request: SearchActionRequest): Promise<RunSearchResultActionResponse>;
  /** The action finished; `message` is Rust's optional confirmation text. */
  done(message: string | null): void;
  list?(request: ListSearchResultActionsRequest): Promise<ResultActionDescriptor[]>;
};

const session = Date.now().toString(36);
let requestCounter = 0;

/** Ids only need to be unique for replies still in flight, across reloads of this webview too. */
function nextRequestId(): string {
  requestCounter += 1;
  return `search-action-${session}-${requestCounter}`;
}

function errorText(error: unknown, fallback: string): string {
  if (error instanceof Error && error.message) return error.message;
  return typeof error === 'string' && error ? error : fallback;
}

/**
 * State of the Ctrl+K action panel for one result. Rust owns the action list, every check and the
 * confirmation token; this only shows them and decides which action Enter means.
 */
export class ActionPanelController {
  state = $state<'closed' | 'loading' | 'ready' | 'error'>('closed');
  actions = $state.raw<ResultActionDescriptor[]>([]);
  filter = $state('');
  activeIndex = $state(0);
  confirming = $state<ResultActionId | null>(null);
  message = $state<string | null>(null);
  /** The message reports a failure or refusal. */
  failed = $state(false);
  /** Id of the action Rust is working on. */
  running = $state<ResultActionId | null>(null);

  readonly visible = $derived.by(() => {
    const needle = this.filter.trim().toLocaleLowerCase();
    return needle ? this.actions.filter((action) => action.label.toLocaleLowerCase().includes(needle)) : this.actions;
  });
  readonly active = $derived<ResultActionDescriptor | undefined>(this.visible[this.activeIndex]);
  readonly busy = $derived(this.state === 'loading' || this.running !== null);
  readonly status = $derived.by(() => {
    if (this.state === 'loading') return 'Loading actions…';
    if (this.message !== null) return this.message;
    if (this.state !== 'ready' || this.visible.length > 0) return '';
    return this.actions.length ? 'No matching actions' : 'No actions for this result';
  });

  #target: ActionPanelTarget | null = null;
  #token: string | null = null;
  // Closing or reopening retires whatever is still in flight.
  readonly #latest = createLatest();
  readonly #deps: ActionPanelDeps;

  constructor(deps: ActionPanelDeps) {
    this.#deps = deps;
  }

  async open(target: ActionPanelTarget) {
    this.#reset();
    this.#target = target;
    this.state = 'loading';
    const token = this.#latest.begin();
    const list = this.#deps.list ?? ((request) => commands.listSearchResultActions(request));
    try {
      const actions = await list({ resultId: target.resultId, recordKey: target.recordKey, sequence: this.#deps.sequence() });
      if (!this.#latest.isCurrent(token)) return;
      this.actions = actions;
      this.state = 'ready';
    } catch (error) {
      if (!this.#latest.isCurrent(token)) return;
      this.state = 'error';
      this.#say(errorText(error, 'Actions are unavailable'), true);
    }
  }

  close() {
    this.#latest.retire();
    this.#reset();
  }

  setFilter(value: string) {
    this.filter = value;
    this.#activate(0);
  }

  move(step: 1 | -1) {
    const count = this.visible.length;
    if (count) this.#activate((this.activeIndex + step + count) % count);
  }

  moveToEdge(edge: 'first' | 'last') {
    if (this.visible.length) this.#activate(edge === 'first' ? 0 : this.visible.length - 1);
  }

  /** Make this option the active one without dropping a confirmation that already belongs to it. */
  point(index: number) {
    if (index !== this.activeIndex) this.#activate(index);
  }

  cancelConfirmation() {
    if (this.confirming === null) return;
    this.#dropConfirmation();
    this.#say(null);
  }

  /** Run the active action. A danger action first earns a token from Rust; running it again spends that token. */
  async run() {
    const target = this.#target;
    const action = this.active;
    if (!target || !action || this.state !== 'ready' || this.running !== null) return;
    if (!this.#deps.available()) {
      this.#say('Results are still loading. Try again in a moment.', true);
      return;
    }
    const confirmationToken = this.confirming === action.id ? this.#token : null;
    this.#dropConfirmation();
    this.#say(null);
    this.running = action.id;
    const token = this.#latest.begin();
    let response: RunSearchResultActionResponse;
    try {
      response = await this.#deps.run({
        requestId: nextRequestId(),
        resultId: target.resultId,
        recordKey: target.recordKey,
        sequence: this.#deps.sequence(),
        actionId: action.id,
        ...(confirmationToken === null ? {} : { confirmationToken })
      });
    } catch (error) {
      response = { outcome: 'refused', code: 'failed', message: errorText(error, 'The action could not be started') };
    }
    if (!this.#latest.isCurrent(token)) return;
    this.running = null;
    if (response.outcome === 'done') {
      this.#deps.done(response.message);
    } else if (response.outcome === 'refused') {
      this.#say(response.message, true);
    } else if (this.active?.id === action.id) {
      // The user may have moved on while Rust answered; the token then never becomes spendable.
      this.#token = response.token;
      this.confirming = action.id;
      this.#say(`Press Enter again to confirm: ${response.prompt}`);
    }
  }

  #activate(index: number) {
    this.activeIndex = index;
    this.#dropConfirmation();
    if (this.state === 'ready') this.#say(null);
  }

  #dropConfirmation() {
    this.#token = null;
    this.confirming = null;
  }

  #say(message: string | null, failed = false) {
    this.message = message;
    this.failed = failed;
  }

  #reset() {
    this.state = 'closed';
    this.#target = null;
    this.actions = [];
    this.filter = '';
    this.activeIndex = 0;
    this.running = null;
    this.#dropConfirmation();
    this.#say(null);
  }
}
