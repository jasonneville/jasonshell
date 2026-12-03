import { tick } from 'svelte';
import { SvelteSet } from 'svelte/reactivity';
import { createLatest } from '../../lib/latest';
import {
  deriveQuickCommandPendingInputRequest,
  isQuickCommandRunEventRetired,
  mergeQuickCommandRunHistoryEntries,
  openQuickCommandUrl,
  quickCommandRunRequest,
  readQuickCommandHistory,
  runQuickCommand,
  sendQuickCommandInput,
  stopQuickCommand,
  type QuickCommandEntry,
  type QuickCommandInputValue,
  type QuickCommandPendingInputRequest,
  type QuickCommandRunHistoryEntry,
  type QuickCommandRunUpdatedEvent
} from '../../lib/quickCommands';
import {
  TRANSCRIPT_FONT_DEFAULT_PX,
  TranscriptSegmentCache,
  clampTranscriptFontSize,
  historyRunKey,
  isTranscriptFontZoomKey,
  latestRunControlKind,
  normalizeDraftLength,
  type TranscriptSegment
} from './transcript';

const DEFAULT_INPUT_MAX_LENGTH = 4096;

export type HistoryHost = {
  entries(): QuickCommandEntry[];
  /** The id of the command open in the editor; history shows only that command's runs. */
  editorId(): string | null;
  setPanelError(message: string): void;
  clearFormErrors(): void;
  panelElement(): HTMLElement | undefined;
  isDisposed(): boolean;
  /** Notification target processing holds back pushed history frames (it reads authoritatively itself). */
  followPaused(): boolean;
  /** A run was started from `entry`: select it and show its runs. */
  onRunStarted(entry: QuickCommandEntry): void;
};

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function replaceMembers<T>(set: SvelteSet<T>, values: Iterable<T>) {
  const next = new Set(values);
  for (const existing of [...set]) if (!next.has(existing)) set.delete(existing);
  for (const value of next) set.add(value);
}

function selectionWithinShell(shell: HTMLElement): Selection | null {
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) return null;
  const range = selection.getRangeAt(0);
  if (!shell.contains(range.commonAncestorContainer)) return null;
  const anchor = selection.anchorNode;
  const focus = selection.focusNode;
  if (!anchor || !focus) return null;
  const anchorShell = (anchor instanceof Element ? anchor : anchor.parentElement)?.closest('.command-transcript-shell');
  const focusShell = (focus instanceof Element ? focus : focus.parentElement)?.closest('.command-transcript-shell');
  return anchorShell === shell && focusShell === shell ? selection : null;
}

/** Run history, live run updates, stop/run actions, backend input prompts and the transcript view. */
export class CommandHistoryController {
  /** The selected command's runs (updated per animation frame while live updates stream in). */
  history = $state.raw<QuickCommandRunHistoryEntry[]>([]);
  allHistory = $state.raw<QuickCommandRunHistoryEntry[]>([]);
  loading = $state(false);
  runningId = $state<string | null>(null);
  stoppingId = $state<string | null>(null);
  readonly activeRunIds = new SvelteSet<string>();
  readonly activeCommandIds = new SvelteSet<string>();
  readonly stoppingRunIds = new SvelteSet<string>();
  readonly expandedRunIds = new SvelteSet<string>();
  pendingRequest = $state.raw<QuickCommandPendingInputRequest | null>(null);
  pendingDraft = $state('');
  pendingBusy = $state(false);
  pendingError = $state('');
  /** A secret prompt's value is shown as text (eye toggle); reset when focus leaves the bar or the request changes. */
  pendingRevealed = $state(false);
  pendingFieldElement = $state<HTMLInputElement | HTMLTextAreaElement | null>(null);
  transcriptFontSize = $state(TRANSCRIPT_FONT_DEFAULT_PX);

  #reads = createLatest();
  #readCount = 0;
  /** The newest feed frame received while following was paused; applied on resume. */
  #heldRuns: QuickCommandRunHistoryEntry[] | null = null;
  #updateFrame: number | null = null;
  #updateQueued = false;
  #tailFrame: number | null = null;
  #tailPending = false;
  readonly #tailAttached = new WeakMap<HTMLElement, boolean>();
  readonly #scrollIntent = new WeakSet<HTMLElement>();
  #pointerScrollShell: HTMLElement | null = null;
  readonly #segmentCache = new TranscriptSegmentCache();
  readonly #host: HistoryHost;

  constructor(host: HistoryHost) {
    this.#host = host;
  }

  /** Counts every history read begun or invalidated; a change means a newer read superseded an older one. */
  get readRevision(): number {
    return this.#readCount;
  }

  /** Supersede any in-flight history read. */
  invalidateReads() {
    this.#readCount += 1;
    this.#reads.retire();
  }

  /**
   * A frame of the `quick-command-history` feed: Rust pushes it when a run starts, prompts, is stopped or finishes
   * (output chunks travel on the run-updated stream). There is no polling.
   */
  receiveFeed(runs: QuickCommandRunHistoryEntry[]) {
    if (this.#host.isDisposed()) return;
    if (this.#host.followPaused()) {
      this.#heldRuns = runs;
      return;
    }
    this.applySnapshot(mergeQuickCommandRunHistoryEntries(this.allHistory, runs));
  }

  /** Notification target processing ended: apply the newest frame it held back. */
  resumeFeed() {
    const held = this.#heldRuns;
    this.#heldRuns = null;
    if (held) this.receiveFeed(held);
  }

  dispose() {
    if (this.#updateFrame !== null) window.cancelAnimationFrame(this.#updateFrame);
    if (this.#tailFrame !== null) window.cancelAnimationFrame(this.#tailFrame);
    this.#updateQueued = false;
    this.#tailPending = false;
  }

  syncVisibleHistory() {
    const id = this.#host.editorId();
    this.history = id ? this.allHistory.filter((run) => run.commandId === id) : [];
  }

  commandLabelFor(commandId: string): string {
    return this.#host.entries().find((entry) => entry.id === commandId)?.label ?? commandId;
  }

  async refresh(): Promise<void> {
    if (this.#host.isDisposed()) return;
    this.#readCount += 1;
    const token = this.#reads.begin();
    const selectedId = this.#host.editorId();
    this.loading = true;
    const isCurrent = () => this.#reads.isCurrent(token) && this.#host.editorId() === selectedId;
    try {
      const allRuns = await readQuickCommandHistory();
      if (this.#host.isDisposed()) return;
      if (!isCurrent()) return;
      this.applySnapshot(mergeQuickCommandRunHistoryEntries(this.allHistory, allRuns));
    } catch (error) {
      if (this.#host.isDisposed()) return;
      if (!isCurrent()) return;
      this.#host.setPanelError(errorText(error));
    } finally {
      if (!this.#host.isDisposed() && isCurrent()) this.loading = false;
    }
  }

  applySnapshot(snapshot: QuickCommandRunHistoryEntry[]) {
    this.allHistory = snapshot;
    this.syncVisibleHistory();
    const running = snapshot.filter((run) => run.running);
    replaceMembers(this.activeRunIds, running.map((run) => run.runId));
    replaceMembers(this.activeCommandIds, running.map((run) => run.commandId));
    replaceMembers(this.stoppingRunIds, [...this.stoppingRunIds].filter((id) => this.activeRunIds.has(id)));
    const known = new Set(snapshot.map(historyRunKey));
    const nextExpanded = new Set([...this.expandedRunIds].filter((id) => known.has(id)));
    for (const run of this.history) if (run.running) nextExpanded.add(historyRunKey(run));
    replaceMembers(this.expandedRunIds, nextExpanded);
    this.updatePendingFromHistory();
    this.scheduleTranscriptTail();
  }

  /** Merge a freshly read snapshot and expand only the notified run among the completed ones. */
  showNotifiedRun(snapshot: QuickCommandRunHistoryEntry[], matchTarget: (run: QuickCommandRunHistoryEntry) => boolean, run: QuickCommandRunHistoryEntry) {
    this.invalidateReads();
    this.loading = false;
    this.applySnapshot(snapshot);
    const otherCompleted = new Set(this.history.filter((item) => !item.running && !matchTarget(item)).map(historyRunKey));
    replaceMembers(this.expandedRunIds, [...this.expandedRunIds].filter((key) => !otherCompleted.has(key)).concat(historyRunKey(run)));
  }

  /**
   * Start `entry`, with the declared input values when it has any. Resolves to null once the run started, otherwise to
   * the error text; that text goes to the panel error line unless `reportError` is false (the run form shows its own).
   */
  async runEntry(entry: QuickCommandEntry, inputs?: QuickCommandInputValue[], { reportError = true }: { reportError?: boolean } = {}): Promise<string | null> {
    if (this.#host.isDisposed()) return 'The panel was closed.';
    this.runningId = entry.id;
    this.#host.setPanelError('');
    this.#host.clearFormErrors();
    const priorRunIds = new Set(this.allHistory.filter((run) => run.commandId === entry.id).map(historyRunKey));
    try {
      const { runId } = await runQuickCommand(quickCommandRunRequest(entry.id, inputs));
      if (this.#host.isDisposed()) return null;
      this.activeCommandIds.add(entry.id);
      this.activeRunIds.add(runId);
      replaceMembers(this.expandedRunIds, [...this.expandedRunIds].filter((id) => !priorRunIds.has(id)).concat(runId));
      this.#host.onRunStarted(entry);
      await this.refresh();
      return null;
    } catch (error) {
      const message = errorText(error);
      if (!this.#host.isDisposed() && reportError) this.#host.setPanelError(message);
      return message;
    } finally {
      if (!this.#host.isDisposed()) this.runningId = null;
    }
  }

  async stopEntry(id: string) {
    if (this.#host.isDisposed()) return;
    this.stoppingId = id;
    this.#host.setPanelError('');
    try {
      await this.refresh();
      const activeRun = this.allHistory.find((run) => run.commandId === id && run.running);
      if (this.#host.isDisposed()) return;
      if (!activeRun) { await this.refresh(); return; }
      await stopQuickCommand({ id, processId: activeRun.processId, runId: activeRun.runId });
      if (this.#host.isDisposed()) return;
      await this.refresh();
    } catch (error) {
      if (this.#host.isDisposed()) return;
      this.#host.setPanelError(errorText(error));
    } finally {
      if (!this.#host.isDisposed()) this.stoppingId = null;
    }
  }

  isRunStopping(run: QuickCommandRunHistoryEntry): boolean {
    return run.running && (latestRunControlKind(run) === 'stopping' || this.stoppingRunIds.has(run.runId));
  }

  isCommandStopping(commandId: string): boolean {
    return this.allHistory.some((run) => run.commandId === commandId && this.isRunStopping(run));
  }

  isRunExpanded(run: QuickCommandRunHistoryEntry): boolean {
    return this.expandedRunIds.has(historyRunKey(run));
  }

  handleRunToggle = (event: Event, run: QuickCommandRunHistoryEntry) => {
    const details = event.currentTarget as HTMLDetailsElement | null;
    if (!details) return;
    if (run.running) {
      details.open = true;
      this.scheduleTranscriptTail();
      return;
    }
    const id = historyRunKey(run);
    if (details.open) {
      this.expandedRunIds.add(id);
      this.scheduleTranscriptTail();
    } else {
      this.expandedRunIds.delete(id);
    }
  };

  handleRunUpdated(payload: QuickCommandRunUpdatedEvent) {
    if (this.#host.isDisposed()) return;
    const existing = this.allHistory.find((run) => run.runId === payload.runId) ?? null;
    if (isQuickCommandRunEventRetired(this.allHistory, payload) || (existing && !existing.running)) return;
    const finished = payload.kind === 'exit' || payload.kind === 'stopped';
    this.allHistory = mergeQuickCommandRunHistoryEntries(this.allHistory, [{
      runId: payload.runId,
      commandId: payload.commandId,
      startedAtEpochMs: existing?.startedAtEpochMs ?? payload.atEpochMs ?? Date.now(),
      finishedAtEpochMs: finished ? payload.atEpochMs ?? Date.now() : (existing?.finishedAtEpochMs ?? payload.atEpochMs ?? Date.now()),
      processId: payload.processId,
      exitCode: payload.kind === 'exit' ? (() => { const code = Number.parseInt(payload.body, 10); return Number.isFinite(code) ? code : null; })() : existing?.exitCode ?? null,
      stdout: existing?.stdout ?? '',
      stderr: existing?.stderr ?? '',
      stdoutTruncated: existing?.stdoutTruncated ?? false,
      stderrTruncated: existing?.stderrTruncated ?? false,
      running: !finished,
      transcript: [payload]
    }]);
    const running = this.allHistory.filter((run) => run.running);
    replaceMembers(this.activeRunIds, running.map((run) => run.runId));
    replaceMembers(this.activeCommandIds, running.map((run) => run.commandId));
    const retainedKeys = new Set(this.allHistory.map(historyRunKey));
    replaceMembers(this.expandedRunIds, [...this.expandedRunIds].filter((id) => retainedKeys.has(id)));
    replaceMembers(this.stoppingRunIds, [...this.stoppingRunIds].filter((id) => this.activeRunIds.has(id)));
    if (payload.kind === 'stopping') this.stoppingRunIds.add(payload.runId);
    else if (payload.kind === 'stop-failed' || finished) this.stoppingRunIds.delete(payload.runId);
    if ((payload.kind === 'stop-failed' || finished) && this.stoppingId === payload.commandId) this.stoppingId = null;
    if (finished) {
      this.activeRunIds.delete(payload.runId);
      replaceMembers(this.activeCommandIds, this.allHistory.filter((run) => run.running).map((run) => run.commandId));
    }
    if (this.#updateFrame !== null) return;
    this.#updateQueued = true;
    this.#updateFrame = window.requestAnimationFrame(() => {
      if (this.#host.isDisposed()) return;
      this.#updateFrame = null;
      if (!this.#updateQueued) return;
      this.#updateQueued = false;
      this.syncVisibleHistory();
      this.updatePendingFromHistory();
      this.scheduleTranscriptTail();
    });
  }

  // --- backend input prompt -------------------------------------------------------------------

  get pendingMaxLength(): number {
    return this.pendingRequest?.maxLength ?? DEFAULT_INPUT_MAX_LENGTH;
  }

  updatePendingFromHistory() {
    const current = this.pendingRequest;
    const run = this.allHistory.find((entry) => entry.runId === current?.runId && deriveQuickCommandPendingInputRequest(entry))
      ?? this.allHistory.find((entry) => deriveQuickCommandPendingInputRequest(entry));
    this.pendingRequest = run ? deriveQuickCommandPendingInputRequest(run) : null;
    if (this.pendingRequest?.requestId !== current?.requestId || this.pendingRequest?.runId !== current?.runId) this.pendingRevealed = false;
    if (!this.pendingRequest) {
      this.pendingDraft = '';
      this.pendingError = '';
    }
  }

  /** Ctrl+Shift+I: move focus to the waiting prompt. False when nothing is waiting. */
  focusPendingField(): boolean {
    const field = this.pendingFieldElement;
    if (!this.pendingRequest || !field?.isConnected || field.disabled) return false;
    field.focus();
    return true;
  }

  /** The panel was hidden: a secret prompt showing its value as text is cleared and masked again. */
  clearRevealedSecret() {
    if (!this.pendingRevealed) return;
    this.pendingRevealed = false;
    if (this.pendingRequest?.secret) this.pendingDraft = '';
  }

  togglePendingReveal = () => {
    this.pendingRevealed = !this.pendingRevealed;
  };

  /** Re-hide a revealed secret once focus leaves the prompt bar. */
  handlePendingFocusOut = (event: FocusEvent) => {
    const bar = event.currentTarget as HTMLElement;
    if (event.relatedTarget instanceof Node && bar.contains(event.relatedTarget)) return;
    this.pendingRevealed = false;
  };

  setPendingDraft(value: string) {
    this.pendingDraft = normalizeDraftLength(value, this.pendingMaxLength);
  }

  async submitPendingInput() {
    if (this.#host.isDisposed()) return;
    const request = this.pendingRequest;
    if (!request || this.pendingBusy) return;
    this.pendingBusy = true;
    this.pendingError = '';
    try {
      const maxLength = this.pendingMaxLength;
      const value = normalizeDraftLength(this.pendingDraft, maxLength);
      this.pendingDraft = value;
      await sendQuickCommandInput({ id: request.commandId, runId: request.runId, processId: request.processId, requestId: request.requestId, value, secret: request.secret, maxLength });
      if (this.#host.isDisposed()) return;
      this.pendingDraft = '';
      await this.refresh();
    } catch (error) {
      if (this.#host.isDisposed()) return;
      this.pendingError = errorText(error);
    } finally {
      if (!this.#host.isDisposed()) this.pendingBusy = false;
    }
  }

  clearPendingDraft = () => {
    this.pendingDraft = '';
  };

  handlePendingKeydown = (event: KeyboardEvent) => {
    if (event.key === 'Escape') { event.preventDefault(); this.clearPendingDraft(); return; }
    if (event.key === 'Enter' && !event.shiftKey) { event.preventDefault(); void this.submitPendingInput(); }
  };

  // --- transcript view ------------------------------------------------------------------------

  transcriptSegments(runId: string, sequence: number | null | undefined, fallbackKey: string, body: string): TranscriptSegment[] {
    return this.#segmentCache.segments(runId, sequence, fallbackKey, body);
  }

  zoomTranscriptFont(delta: number) {
    const next = clampTranscriptFontSize(this.transcriptFontSize + delta);
    if (next === this.transcriptFontSize) return;
    this.transcriptFontSize = next;
    this.scheduleTranscriptTail();
  }

  handleTranscriptKeydown = (event: KeyboardEvent) => {
    if (isTranscriptFontZoomKey(event)) {
      event.preventDefault();
      event.stopPropagation();
      this.zoomTranscriptFont(event.key === '-' ? -1 : 1);
      return;
    }
    if (!(event.ctrlKey || event.metaKey) || event.key.toLowerCase() !== 'c') return;
    const shell = event.currentTarget as HTMLElement;
    if (!selectionWithinShell(shell)) return;
    try { if (document.execCommand('copy')) { event.preventDefault(); event.stopPropagation(); } } catch { /* native default */ }
  };

  handleTranscriptFontZoomWheel = (event: WheelEvent) => {
    if (!event.ctrlKey) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.deltaY !== 0) this.zoomTranscriptFont(event.deltaY > 0 ? -1 : 1);
  };

  handleTranscriptContextMenu = (event: MouseEvent) => {
    const shell = event.currentTarget as HTMLElement;
    if (selectionWithinShell(shell)) event.stopPropagation();
  };

  #shellForEvent(event: Event): HTMLElement | null {
    const target = event.target;
    return target instanceof Element ? target.closest<HTMLElement>('.command-transcript-shell') : null;
  }

  markTranscriptScrollIntent = (event: Event) => {
    if (event instanceof WheelEvent && event.ctrlKey) return;
    const shell = this.#shellForEvent(event);
    if (!shell) return;
    if (event instanceof KeyboardEvent && (event.ctrlKey || event.metaKey || event.altKey || !['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End', ' '].includes(event.key))) return;
    if (event instanceof PointerEvent) {
      const bounds = shell.getBoundingClientRect();
      if (event.target !== shell || event.clientX < bounds.right - Math.max(16, shell.offsetWidth - shell.clientWidth)) return;
      this.#pointerScrollShell = shell;
      return;
    }
    this.#scrollIntent.add(shell);
    window.requestAnimationFrame(() => this.#scrollIntent.delete(shell));
  };

  endTranscriptPointerScroll = () => {
    this.#pointerScrollShell = null;
  };

  handleTranscriptScroll = (event: Event) => {
    const shell = this.#shellForEvent(event);
    if (!shell) return;
    if (!this.#scrollIntent.has(shell) && this.#pointerScrollShell !== shell) return;
    this.#scrollIntent.delete(shell);
    this.#tailAttached.set(shell, shell.scrollHeight - shell.scrollTop - shell.clientHeight <= 2);
  };

  /** Keep each transcript pinned to its newest line unless the user scrolled away from the bottom. */
  scheduleTranscriptTail() {
    if (this.#tailPending || this.#host.isDisposed()) return;
    this.#tailPending = true;
    void tick().then(() => {
      if (this.#host.isDisposed()) return;
      this.#tailFrame = window.requestAnimationFrame(() => {
        this.#tailFrame = null;
        this.#tailPending = false;
        for (const shell of this.#host.panelElement()?.querySelectorAll<HTMLElement>('.command-transcript-shell') ?? []) {
          if (this.#tailAttached.get(shell) !== false) shell.scrollTop = shell.scrollHeight;
        }
      });
    });
  }

  async openTranscriptUrl(url: string) {
    try {
      await openQuickCommandUrl(url);
    } catch (error) {
      this.#host.setPanelError(errorText(error));
    }
  }

  handleTranscriptUrlClick = (event: MouseEvent, url: string) => {
    event.preventDefault();
    void this.openTranscriptUrl(url);
  };

  handleTranscriptUrlAuxClick = (event: MouseEvent, url: string) => {
    event.preventDefault();
    event.stopPropagation();
    void this.openTranscriptUrl(url);
  };

  handleTranscriptUrlContextMenu = (event: MouseEvent) => {
    event.preventDefault();
    event.stopPropagation();
  };
}
