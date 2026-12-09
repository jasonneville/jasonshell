import { FitAddon } from '@xterm/addon-fit';
import { SearchAddon } from '@xterm/addon-search';
import { Terminal } from '@xterm/xterm';
import { tick } from 'svelte';
import type { StackTerminalSession } from '../../lib/persistentTerminal';
import { bindTerminalTheme } from '../../lib/terminalTheme';
import {
  beginTerminalCommandRecord,
  createTerminalCommandState,
  parseTerminalShellSequence,
  reduceTerminalShellMarker,
  type TerminalCommandRecord,
  type TerminalCommandState
} from '../stack-browser/terminalShellIntegration';
import { SerialQueue } from './serialQueue';
import { errorMessage } from './terminalErrors';
import { reduceTerminalInput } from './terminalInput';
import { stripTerminalAnsiControls, terminalOutputHasVisibleText, type TerminalSessionLogs } from './terminalOutput';
import type { TerminalOutputData, TerminalSubscription, TerminalTransport } from './terminalTransport';
import type { TerminalTitleInputs } from './terminalTitles';
import {
  bindTerminalScreenReaderMode,
  commandOutputText,
  registerShellIntegrationHandlers,
  terminalOptions,
  visibleBufferText
} from './terminalXtermSupport';

export type TerminalLifecycleState = 'not-started' | 'scheduled' | 'starting' | 'waiting' | 'running' | 'failed' | 'exited';

export interface TerminalIo {
  resize(sessionId: string, cols: number, rows: number, pixelWidth: number, pixelHeight: number): Promise<unknown>;
  write(sessionId: string, data: string): Promise<unknown>;
}

/** What a pane needs from the panel around it. The panel owns the tree, the tabs and the UI state. */
export interface TerminalPaneHooks {
  io: TerminalIo;
  transport: TerminalTransport;
  logs: TerminalSessionLogs;
  isInTree(paneId: string, sessionId: string): boolean;
  fontSize(): number;
  /** The xterm custom key handler; returns false to swallow the key. */
  handleKey(runtime: TerminalPaneRuntime, event: KeyboardEvent): boolean;
  /** Output reached the pane (before it is rendered); drives the top-bar activity animation. */
  outputObserved(sessionId: string): void;
  commandSubmitted(sessionId: string, commandText: string): void;
  commandEnded(sessionId: string): void;
  /** The tracked typed line of this pane changed (typing, submit, Ctrl+C, erase, accepted suggestion). */
  inputChanged?(runtime: TerminalPaneRuntime): void;
  /** Merge into the session list entry and into every runtime of that session. */
  patchSession(sessionId: string, patch: Partial<StackTerminalSession>): void;
  sessionEnded(sessionId: string): void;
  report(context: string, error: unknown): void;
  /** True while the panel window is being resized by its rails: refits (and PTY resizes) wait for the end. */
  fitDeferred?(): boolean;
}

const STARTUP_STILL_WAITING_MS = 1200;

/**
 * Erases `count` typed characters. DEL (0x7f) is plain Backspace under ConPTY/PSReadLine; 0x08 would arrive
 * as Ctrl+Backspace (BackwardKillWord) and erase whole words.
 */
function eraseTypedInput(count: number): string {
  return '\u007f'.repeat(Math.max(0, count));
}

/** End key as xterm sends it (normal cursor mode); moves the shell cursor to the end of the input line. */
const TERMINAL_END_KEY = '\u001b[F';
const ACCEPT_ECHO_TIMEOUT_MS = 1000;

/** Control bytes the keystroke tracker cannot model: anything below 0x20 except Enter, line feed and Ctrl+C. */
function isUntrackedControl(ch: string): boolean {
  const code = ch.charCodeAt(0);
  return code < 0x20 && ch !== '\r' && ch !== '\n' && ch !== '\u0003';
}

interface TerminalInputAnchor {
  /** Absolute buffer row (baseY + cursorY) when no marker is available. */
  row: number;
  column: number;
  /** Column count at capture; a resize reflows the buffer and invalidates the anchor. */
  cols: number;
  marker: { line: number; isDisposed?: boolean; dispose(): void } | null;
}

/** The input line as the shell drew it, from the anchor to the end of its logical (wrapped) line. */
export interface TerminalRealLine {
  /** Text from the anchor up to the cursor (keeps spaces the user typed before the cursor). */
  beforeCursor: string;
  /** Whole logical line from the anchor, right-trimmed. */
  full: string;
  /** Only blanks follow the cursor on the logical line. */
  atEnd: boolean;
  row: number;
  column: number;
}

type BufferLineLike = { translateToString?: (trimRight?: boolean) => string; isWrapped?: boolean };
type BufferLike = { baseY?: number; cursorY?: number; cursorX?: number; getLine?: (index: number) => BufferLineLike | undefined };

/**
 * Reads the input line out of an xterm buffer. Null when the buffer cannot confirm it: no line API, anchor row
 * gone, or the cursor not on the anchor's logical line at or after the anchor. Offsets assume one cell per
 * character (wide glyphs are not modelled).
 */
export function readTerminalInputLine(buffer: BufferLike | undefined, row: number, column: number, cols: number): TerminalRealLine | null {
  if (!buffer || typeof buffer.getLine !== 'function' || !(row >= 0) || !(column >= 0) || !(cols > 0)) return null;
  const cursorRow = Number(buffer.baseY) + Number(buffer.cursorY);
  const cursorX = Number(buffer.cursorX);
  if (!Number.isFinite(cursorRow) || !Number.isFinite(cursorX)) return null;
  const first = buffer.getLine(row);
  if (!first || typeof first.translateToString !== 'function') return null;
  const parts = [String(first.translateToString(false))];
  let last = row;
  for (let guard = 0; guard < 256; guard += 1) {
    const next = buffer.getLine(last + 1);
    if (!next || next.isWrapped !== true || typeof next.translateToString !== 'function') break;
    parts.push(String(next.translateToString(false)));
    last += 1;
  }
  if (cursorRow < row || cursorRow > last) return null;
  const cursorOffset = (cursorRow - row) * cols + cursorX;
  if (cursorOffset < column) return null;
  const logical = parts.map((part, index) => (index < parts.length - 1 ? part.padEnd(cols) : part)).join('');
  const fromAnchor = logical.padEnd(cursorOffset).slice(column);
  const beforeCursor = fromAnchor.slice(0, cursorOffset - column);
  const atEnd = fromAnchor.slice(cursorOffset - column).trim() === '';
  return { beforeCursor, full: fromAnchor.replace(/\s+$/, ''), atEnd, row, column };
}

/**
 * One terminal pane: an xterm view bound to a backend session.
 *
 * Output arrives from the transport (text or bytes), is retained in the per-session log for view
 * rebuilds, and is written to xterm while a view is attached. Input is serialised FIFO, preceded by
 * one visible resize. The runtime outlives its xterm view: hiding a tab disposes the view only.
 */
export class TerminalPaneRuntime {
  readonly paneId: string;
  readonly runtimeId: string;

  session = $state.raw<StackTerminalSession>() as StackTerminalSession;
  lifecycle = $state<TerminalLifecycleState>('waiting');
  status = $state('Waiting for terminal output...');
  commandState = $state.raw<TerminalCommandState | null>(null);
  selectedCommandIndex = $state(-1);

  disposed = false;
  host: HTMLElement | null = null;
  terminal: Terminal | null = null;
  outputReceived = false;
  currentInputText = '';
  /**
   * False once the shell may have edited the line in ways the keystroke tracker cannot follow (Tab completion,
   * cursor keys, history recall, Ctrl+A/Ctrl+Backspace/undo: any control byte other than Enter, Ctrl+C and
   * Backspace). A valid read of the real line from the xterm buffer, Enter/Ctrl+C, or this pane replacing the
   * line makes the tracked text trustworthy again. Autocomplete stays hidden while false.
   */
  inputSynced = true;
  /** False while the real line (read from the buffer) continues past the cursor; autocomplete stays hidden. */
  inputCursorAtEnd = true;
  currentInputSelectionActive = false;
  shellCwdMarkerSeen = false;
  visibleResizeSettled = false;

  private fitAddon: FitAddon | null = null;
  private searchAddon: SearchAddon | null = null;
  private resizeObserver: ResizeObserver | null = null;
  private resizeFrame: number | null = null;
  private startupTimer: number | null = null;
  private subscription: TerminalSubscription | null = null;
  private shellParserDisposers: Array<() => void> = [];
  /** Where the typed input starts in the buffer; captured at the first keystroke of a fresh line. */
  private inputAnchor: TerminalInputAnchor | null = null;
  private writeParsedSubscription: { dispose(): void } | null = null;
  private bufferReadScheduled = false;
  /** The line as the screen last confirmed it ('' for a fresh, erased or replaced line); bounds echo-lag skips. */
  private confirmedLineText = '';
  /** An accepted suggestion still being echoed: reads are ignored until the screen shows it (or a timeout). */
  private pendingAccept: { text: string; timer: number } | null = null;
  private disposeTheme: (() => void) | null = null;
  private disposeScreenReaderMode: (() => void) | null = null;
  private visibleResizePromise: Promise<void> | null = null;
  private lastResizeKey = '';
  private replayed = false;
  private readonly resizeQueue = new SerialQueue();
  private readonly writeQueue = new SerialQueue();
  private readonly decoder = new TextDecoder();
  private readonly hooks: TerminalPaneHooks;

  constructor(session: StackTerminalSession, paneId: string, runtimeId: string, hooks: TerminalPaneHooks) {
    this.session = session;
    this.paneId = paneId;
    this.runtimeId = runtimeId;
    this.hooks = hooks;
    this.commandState = createTerminalCommandState(session.sessionId, session.cwd);
  }

  get sessionId(): string {
    return this.session.sessionId;
  }

  /** True while this runtime is the one shown for its pane. A hidden or replaced runtime ignores all work. */
  live(): boolean {
    return !this.disposed && this.hooks.isInTree(this.paneId, this.session.sessionId);
  }

  hasAttachedTerminal(): boolean {
    const element = this.terminal?.element;
    return Boolean(element && this.host?.contains(element));
  }

  titleInputs(): TerminalTitleInputs {
    return { cwd: this.session.cwd, currentInputText: this.currentInputText, commandState: this.commandState };
  }

  applySession(patch: Partial<StackTerminalSession>): void {
    this.session = { ...this.session, ...patch };
  }

  // ---- view lifecycle -------------------------------------------------------------------------------

  attachHost(node: HTMLElement): void {
    if (!this.live()) return;
    this.host = node;
    this.ensureView();
    this.replay();
    this.scheduleFit();
  }

  detachHost(node: HTMLElement): void {
    if (this.host === node) this.host = null;
  }

  ensureView(): void {
    const host = this.host;
    if (!this.live() || !host) return;
    if (this.terminal?.element && host.contains(this.terminal.element)) return;
    this.disposeView();
    const xterm = new Terminal(terminalOptions(this.hooks.fontSize()));
    this.terminal = xterm;
    this.fitAddon = new FitAddon();
    this.searchAddon = new SearchAddon();
    xterm.loadAddon(this.fitAddon);
    xterm.loadAddon(this.searchAddon);
    xterm.onData((data) => {
      if (!this.live()) return;
      this.trackInput(data);
      this.write(data).catch((error) => this.hooks.report('Terminal input write failed', error));
    });
    this.shellParserDisposers = registerShellIntegrationHandlers(xterm, (data) => this.handleShellSequence(data));
    const onWriteParsed = (xterm as { onWriteParsed?: (listener: () => void) => { dispose(): void } }).onWriteParsed;
    this.writeParsedSubscription = typeof onWriteParsed === 'function' ? onWriteParsed.call(xterm, () => this.scheduleBufferRead()) : null;
    xterm.attachCustomKeyEventHandler((event) => this.hooks.handleKey(this, event));
    xterm.open(host);
    this.disposeTheme = bindTerminalTheme(xterm);
    this.disposeScreenReaderMode = bindTerminalScreenReaderMode(xterm);
    this.resizeObserver = new ResizeObserver(() => this.scheduleFit());
    this.resizeObserver.observe(host);
    void tick().then(() => {
      if (!this.live()) return;
      this.fitQuietly();
      this.scheduleFit();
      this.replay();
    });
  }

  /** Tears down the xterm view but keeps the runtime and its session (the log still holds the output). */
  disposeView(): void {
    const replayOnReattach = !this.disposed && Boolean(this.terminal);
    if (this.resizeFrame !== null) {
      window.cancelAnimationFrame(this.resizeFrame);
      this.resizeFrame = null;
    }
    this.resizeObserver?.disconnect();
    this.resizeObserver = null;
    this.shellParserDisposers.forEach((dispose) => dispose());
    this.shellParserDisposers = [];
    this.writeParsedSubscription?.dispose();
    this.writeParsedSubscription = null;
    this.dropInputAnchor();
    this.disposeTheme?.();
    this.disposeTheme = null;
    this.disposeScreenReaderMode?.();
    this.disposeScreenReaderMode = null;
    this.fitAddon?.dispose();
    this.fitAddon = null;
    this.searchAddon?.dispose();
    this.searchAddon = null;
    this.terminal?.dispose();
    this.terminal = null;
    if (replayOnReattach) this.replayed = false;
    this.lastResizeKey = '';
  }

  /** The tab holding this pane was hidden: stop work, drop the view, remember to replay on return. */
  detachForHiddenTab(): void {
    this.stopStreaming();
    this.clearStartupTimer();
    this.disposeView();
    this.host = null;
    this.visibleResizeSettled = false;
    this.visibleResizePromise = null;
    this.replayed = false;
  }

  /** Stop all work for this runtime now; its xterm view stays until `dispose()` (a restart keeps it up while stopping). */
  retire(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.stopStreaming();
    this.clearStartupTimer();
    this.host = null;
    this.visibleResizeSettled = false;
    this.visibleResizePromise = null;
  }

  dispose(): void {
    this.retire();
    this.disposeView();
  }

  focus(): void {
    this.ensureView();
    this.terminal?.focus();
  }

  // ---- search ---------------------------------------------------------------------------------------

  findNext(query: string): void {
    this.searchAddon?.findNext(query);
  }

  findPrevious(query: string): void {
    this.searchAddon?.findPrevious(query);
  }

  // ---- output ---------------------------------------------------------------------------------------

  startStreaming(): void {
    this.stopStreaming();
    if (!this.live()) return;
    this.subscription = this.hooks.transport.subscribe(this.session.sessionId, {
      output: (data, written) => this.receive(data, written),
      cwd: (cwd) => {
        if (!this.shellCwdMarkerSeen) this.applyCwd(cwd);
      },
      exited: () => this.handleExited(),
      failed: (error) => this.handleFailed(error)
    });
  }

  stopStreaming(): void {
    this.subscription?.dispose();
    this.subscription = null;
  }

  /** `written` acknowledges the bytes to the backend: after xterm consumed them, at once when nothing renders them. */
  receive(data: TerminalOutputData, written: () => void = () => {}): void {
    if (!this.live()) {
      written();
      return;
    }
    this.hooks.outputObserved(this.session.sessionId);
    const text = typeof data === 'string' ? data : this.decoder.decode(data, { stream: true });
    const visible = text.length > 0 && terminalOutputHasVisibleText(text);
    const attached = this.hasAttachedTerminal();
    if (visible && attached) {
      this.outputReceived = true;
      this.lifecycle = 'running';
      this.status = '';
      if (!this.session.running) this.applySession({ running: true });
      this.clearStartupTimer();
    } else if (visible && !attached && this.lifecycle !== 'failed' && this.lifecycle !== 'exited') {
      this.status = 'Attaching terminal view...';
    }
    if (text) {
      const log = this.hooks.logs.get(this.session.sessionId);
      log.replay.append(text);
      log.recent.append(stripTerminalAnsiControls(text));
    }
    if (attached && data.length > 0 && this.terminal) this.terminal.write(data, written);
    else written();
  }

  /** Writes the retained session output into a freshly attached xterm, once per view. */
  replay(): void {
    if (!this.live() || this.replayed || !this.hasAttachedTerminal()) return;
    // Output received from now on is written live; the view is complete once it has the log.
    this.replayed = true;
    const text = this.hooks.logs.get(this.session.sessionId).replay.toString();
    if (!text) return;
    if (terminalOutputHasVisibleText(text)) {
      this.outputReceived = true;
      if (this.lifecycle !== 'failed' && this.lifecycle !== 'exited') {
        this.lifecycle = 'running';
        this.status = '';
      }
      this.clearStartupTimer();
    }
    this.terminal?.write(text);
  }

  private handleExited(): void {
    if (!this.live()) return;
    this.clearStartupTimer();
    this.lifecycle = this.outputReceived ? 'exited' : 'failed';
    this.status = this.outputReceived ? 'Terminal exited' : 'Terminal exited before output';
    this.applySession({ running: false });
    this.hooks.sessionEnded(this.session.sessionId);
  }

  private handleFailed(error: unknown): void {
    if (!this.live()) return;
    this.lifecycle = this.outputReceived ? 'exited' : 'failed';
    this.status = errorMessage(error, 'Terminal output unavailable');
    console.error('Failed to attach persistent terminal output', error);
  }

  startStartupTimer(): void {
    this.clearStartupTimer();
    if (!this.live()) return;
    this.startupTimer = window.setTimeout(() => {
      this.startupTimer = null;
      if (!this.live()) return;
      if (!this.outputReceived && (this.lifecycle === 'starting' || this.lifecycle === 'waiting')) {
        this.status = 'Still waiting for terminal output...';
      }
    }, STARTUP_STILL_WAITING_MS);
  }

  clearStartupTimer(): void {
    if (this.startupTimer !== null) {
      window.clearTimeout(this.startupTimer);
      this.startupTimer = null;
    }
  }

  // ---- size and input -------------------------------------------------------------------------------

  scheduleFit(): void {
    if (this.resizeFrame !== null) window.cancelAnimationFrame(this.resizeFrame);
    // A rail drag resizes the window every frame; the controller refits once when the gesture ends.
    if (!this.live() || this.hooks.fitDeferred?.()) {
      this.resizeFrame = null;
      return;
    }
    this.resizeFrame = window.requestAnimationFrame(() => {
      this.resizeFrame = null;
      if (this.live()) this.fitQuietly();
    });
  }

  /** `resizeToFit` already logs a failure; callers that cannot await just must not leak the rejection. */
  fitQuietly(): Promise<void> {
    return this.resizeToFit().catch(() => undefined);
  }

  async resizeToFit(): Promise<void> {
    // Also covers a fit already queued (frame, open retry, pre-input) when a rail drag starts.
    if (!this.live() || !this.terminal || !this.fitAddon || this.hooks.fitDeferred?.()) return;
    try {
      this.fitAddon.fit();
      const width = this.host?.clientWidth ?? 0;
      const height = this.host?.clientHeight ?? 0;
      const { cols, rows } = this.terminal;
      const sessionId = this.session.sessionId;
      const resizeKey = `${sessionId}:${cols}:${rows}:${width}:${height}`;
      if (resizeKey === this.lastResizeKey || cols <= 0 || rows <= 0) {
        this.visibleResizeSettled = resizeKey === this.lastResizeKey && cols > 0 && rows > 0;
        return;
      }
      this.lastResizeKey = resizeKey;
      await this.resizeQueue.run(() => this.hooks.io.resize(sessionId, cols, rows, width, height), () => this.live());
      if (!this.live()) return;
      this.visibleResizeSettled = true;
    } catch (error) {
      if (!this.live()) return;
      this.visibleResizeSettled = false;
      this.lastResizeKey = '';
      console.debug('Persistent terminal pane fit unavailable', error);
      throw error;
    }
  }

  /** A panel (re)open or font change invalidates the last reported geometry. */
  invalidateSize(): void {
    this.lastResizeKey = '';
    this.visibleResizeSettled = false;
  }

  applyFontSize(size: number): void {
    if (this.terminal) this.terminal.options.fontSize = size;
    this.invalidateSize();
    this.scheduleFit();
  }

  private async ensureVisibleResizeBeforeInput(): Promise<void> {
    if (!this.live() || this.visibleResizeSettled) return;
    if (this.visibleResizePromise) {
      await this.visibleResizePromise;
      return;
    }
    const pending = this.resizeToFit()
      .catch((error) => console.debug('Persistent terminal pane input proceeding without visible resize', error))
      .finally(() => {
        if (this.live()) this.visibleResizePromise = null;
      });
    this.visibleResizePromise = pending;
    await pending;
  }

  /** Visible resize first, then the write, FIFO with every other write of this pane. */
  async write(data: string): Promise<void> {
    if (!this.live() || !data) return;
    const sessionId = this.session.sessionId;
    await this.ensureVisibleResizeBeforeInput();
    if (!this.live()) return;
    await this.writeQueue.run(() => this.hooks.io.write(sessionId, data), () => this.live());
  }

  trackInput(data: string): void {
    if (!this.live()) return;
    this.currentInputSelectionActive = false;
    const reduced = this.updateTrackedLine(data);
    for (const { text: submitted, synced } of reduced.submitted) {
      this.hooks.commandSubmitted(this.session.sessionId, submitted);
      // An unsynced line is not what the shell ran (e.g. `git st` + Left arrives as `git st[D`): leave the
      // record to the shell-integration markers rather than store junk that would resurface as a suggestion.
      if (this.commandState && synced) {
        this.commandState = beginTerminalCommandRecord(this.commandState, submitted.trim(), this.cursorLine());
        this.selectedCommandIndex = this.commandState.records.length - 1;
      }
    }
    this.hooks.inputChanged?.(this);
  }

  markInputUnsynced(): void {
    if (!this.live() || !this.inputSynced) return;
    this.inputSynced = false;
    this.hooks.inputChanged?.(this);
  }

  /** Applies typed or pasted bytes to the tracked line and its sync state. */
  private updateTrackedLine(data: string): { text: string; submitted: Array<{ text: string; synced: boolean }> } {
    // The first keystroke of a fresh line: the shell has drawn the prompt and the cursor sits at the input start.
    // The user moved on: an accepted suggestion's echo no longer needs shielding.
    this.clearPendingAccept();
    if (!this.inputAnchor && this.currentInputText === '' && this.inputSynced) this.captureInputAnchor();
    // Per character, so each submitted line carries the sync state of its own segment: an unmodelled control
    // byte (Tab, ESC, Ctrl+A, Ctrl+Backspace...) desyncs the line it is typed on; Enter and Ctrl+C start a
    // fresh, trusted line. Typing while the cursor is inside the line inserts there, which the tracker cannot model.
    const submitted: Array<{ text: string; synced: boolean }> = [];
    let text = this.currentInputText;
    let synced = this.inputSynced && this.inputCursorAtEnd;
    let atEnd = this.inputCursorAtEnd;
    let readAtSubmit = true;
    for (const ch of data) {
      if (isUntrackedControl(ch)) synced = false;
      const reset = ch === '\r' || ch === '\n' || ch === '\u0003';
      if ((ch === '\r' || ch === '\n') && !synced && readAtSubmit) {
        // The shell runs what it shows: prefer the real line over the tracker's guess (only for the line on screen).
        readAtSubmit = false;
        const real = this.readRealLine();
        if (real) {
          text = real.full;
          synced = true;
        }
      }
      const reduced = reduceTerminalInput(text, ch);
      for (const line of reduced.submitted) submitted.push({ text: line, synced });
      text = reduced.text;
      if (reset) {
        synced = true;
        atEnd = true;
        readAtSubmit = false;
        this.confirmedLineText = '';
        this.dropInputAnchor();
      }
    }
    this.inputSynced = synced;
    this.inputCursorAtEnd = atEnd;
    this.currentInputText = text;
    return { text, submitted };
  }

  // ---- real input line from the buffer --------------------------------------------------------------

  private captureInputAnchor(): void {
    const terminal = this.terminal;
    const buffer = terminal?.buffer?.active as BufferLike | undefined;
    if (!terminal || !buffer || this.isAlternateBuffer()) return;
    const row = Number(buffer.baseY) + Number(buffer.cursorY);
    const column = Number(buffer.cursorX);
    if (!Number.isFinite(row) || !Number.isFinite(column)) return;
    const register = (terminal as { registerMarker?: (offset?: number) => TerminalInputAnchor['marker'] | undefined }).registerMarker;
    let marker: TerminalInputAnchor['marker'] = null;
    try {
      marker = typeof register === 'function' ? register.call(terminal, 0) ?? null : null;
    } catch {
      marker = null;
    }
    // Without a marker the absolute row goes stale once scrollback trims lines; only mocks/exotic builds lack registerMarker.
    this.inputAnchor = { row, column, cols: terminal.cols, marker };
  }

  private dropInputAnchor(): void {
    this.inputAnchor?.marker?.dispose();
    this.inputAnchor = null;
    this.clearPendingAccept();
  }

  private clearPendingAccept(): void {
    if (!this.pendingAccept) return;
    window.clearTimeout(this.pendingAccept.timer);
    this.pendingAccept = null;
  }

  /** DELs plus the new text often echo in several parse chunks; transient screens must not reopen the list. */
  private beginPendingAccept(text: string): void {
    this.clearPendingAccept();
    const timer = window.setTimeout(() => {
      if (this.pendingAccept?.timer !== timer) return;
      this.pendingAccept = null;
      this.scheduleBufferRead();
    }, ACCEPT_ECHO_TIMEOUT_MS);
    this.pendingAccept = { text, timer };
  }

  /** The input line as drawn by the shell, or null when the buffer cannot confirm it (then the tracker rules). */
  readRealLine(): TerminalRealLine | null {
    const anchor = this.inputAnchor;
    const terminal = this.terminal;
    if (!anchor || !terminal || this.isAlternateBuffer()) return null;
    if (anchor.marker?.isDisposed || terminal.cols !== anchor.cols) {
      this.dropInputAnchor();
      return null;
    }
    const row = anchor.marker ? anchor.marker.line : anchor.row;
    return readTerminalInputLine(terminal.buffer?.active as BufferLike | undefined, row, anchor.column, terminal.cols);
  }

  /** Coalesces re-reads: one per burst of parsed output, never per byte. */
  private scheduleBufferRead(): void {
    if (this.bufferReadScheduled) return;
    this.bufferReadScheduled = true;
    queueMicrotask(() => {
      this.bufferReadScheduled = false;
      this.syncInputFromBuffer();
    });
  }

  /** After output is parsed: adopt the real line (it is in sync whatever keys produced it). */
  private syncInputFromBuffer(): void {
    if (!this.live()) return;
    const real = this.readRealLine();
    if (!real) return;
    const text = real.atEnd ? real.beforeCursor : real.full;
    if (this.pendingAccept) {
      if (!real.atEnd || text !== this.pendingAccept.text) return;
      this.clearPendingAccept();
    }
    const current = this.currentInputText;
    // Echo lag: the screen is still between the last line it confirmed and what was typed since (or an accepted
    // suggestion being drawn). Any other difference (Ctrl+A+Backspace, Tab completion, recall) is the shell's edit.
    const lagging = this.inputSynced && this.inputCursorAtEnd && real.atEnd && text.length < current.length
      && current.startsWith(text) && text.startsWith(this.confirmedLineText);
    if (lagging) return;
    this.confirmedLineText = text;
    if (text === current && this.inputSynced && this.inputCursorAtEnd === real.atEnd) return;
    this.currentInputText = text;
    this.inputSynced = true;
    this.inputCursorAtEnd = real.atEnd;
    this.hooks.inputChanged?.(this);
  }

  /** True while xterm shows the alternate screen (full-screen apps such as vim or less). Read on demand. */
  isAlternateBuffer(): boolean {
    const buffer = this.terminal?.buffer as { active?: { type?: string }; alternate?: unknown } | undefined;
    if (!buffer?.active) return false;
    return buffer.active.type === 'alternate' || (buffer.alternate !== undefined && buffer.active === buffer.alternate);
  }

  /** Cursor cell in the viewport (column, row), when a view is attached. */
  cursorCell(): { column: number; row: number } | null {
    const buffer = this.terminal?.buffer.active;
    if (!buffer) return null;
    const column = Number(buffer.cursorX);
    const row = Number(buffer.cursorY);
    return { column: Number.isFinite(column) ? column : 0, row: Number.isFinite(row) ? row : 0 };
  }

  /**
   * Replaces the typed line with `text` without running it: one write of a DEL (Backspace) per tracked character
   * followed by the new text, through the same FIFO as every other write.
   */
  replaceInput(text: string): Promise<void> {
    if (!this.live()) return Promise.resolve();
    // The controller only offers this with the cursor at the end; End first keeps the erase correct regardless.
    const data = (this.inputCursorAtEnd ? '' : TERMINAL_END_KEY) + eraseTypedInput(this.currentInputText.length) + text;
    this.currentInputSelectionActive = false;
    this.currentInputText = text;
    this.inputSynced = true;
    this.inputCursorAtEnd = true;
    this.confirmedLineText = '';
    this.beginPendingAccept(text);
    this.hooks.inputChanged?.(this);
    return this.write(data);
  }

  /**
   * Replaces the typed line with `text` and runs it, in one write: (End when the cursor is not at the end) +
   * one DEL per tracked character + text + Enter. Tracked exactly like a typed Enter: the command is recorded,
   * the submit hook fires, and the next keystroke starts a fresh line. No accept echo shield is armed.
   */
  runInput(text: string): Promise<void> {
    if (!this.live()) return Promise.resolve();
    const data = (this.inputCursorAtEnd ? '' : TERMINAL_END_KEY) + eraseTypedInput(this.currentInputText.length) + text + '\r';
    this.currentInputSelectionActive = false;
    this.currentInputText = text;
    this.inputSynced = true;
    this.inputCursorAtEnd = true;
    this.confirmedLineText = '';
    this.trackInput('\r');
    return this.write(data);
  }

  private cursorLine(): number | undefined {
    const buffer = this.terminal?.buffer.active;
    return buffer ? buffer.baseY + buffer.cursorY : undefined;
  }

  selectCurrentInput(): void {
    if (!this.live() || !this.terminal) return;
    const real = this.readRealLine();
    if (real) {
      // Select exactly what the shell shows; the erase that follows uses the same length.
      const text = real.atEnd ? real.beforeCursor : real.full;
      if (!text.length) return;
      this.confirmedLineText = text;
      if (text !== this.currentInputText || !this.inputSynced || this.inputCursorAtEnd !== real.atEnd) {
        this.currentInputText = text;
        this.inputSynced = true;
        this.inputCursorAtEnd = real.atEnd;
        this.hooks.inputChanged?.(this);
      }
      this.terminal.select(real.column, real.row, text.length);
      this.currentInputSelectionActive = true;
      return;
    }
    if (this.currentInputText.length === 0) return;
    const buffer = this.terminal.buffer.active;
    const row = buffer.baseY + buffer.cursorY;
    const startColumn = Math.max(0, buffer.cursorX - this.currentInputText.length);
    this.terminal.select(startColumn, row, this.currentInputText.length);
    this.currentInputSelectionActive = true;
  }

  async deleteSelectedInput(): Promise<void> {
    if (!this.live()) return;
    const length = this.currentInputText.length;
    this.currentInputSelectionActive = false;
    if (length <= 0) return;
    // The erase works backwards from the cursor: move to the end of the line first when it is not there.
    const toEnd = this.inputCursorAtEnd ? '' : TERMINAL_END_KEY;
    this.currentInputText = '';
    this.confirmedLineText = '';
    this.inputCursorAtEnd = true;
    // Erasing the tracked length empties the shell line only if the tracker was in sync; inputSynced stays as is.
    this.hooks.inputChanged?.(this);
    this.terminal?.clearSelection();
    await this.write(toEnd + eraseTypedInput(length));
  }

  // ---- clipboard, commands, text --------------------------------------------------------------------

  async copySelection(): Promise<void> {
    const selection = this.terminal?.getSelection() ?? '';
    if (selection) await navigator.clipboard?.writeText(selection).catch((error) => console.debug('Persistent terminal selection copy unavailable', error));
  }

  async paste(): Promise<void> {
    if (!this.live()) return;
    const text = await navigator.clipboard?.readText().catch((error) => {
      console.debug('Persistent terminal clipboard paste unavailable', error);
      return '';
    });
    if (!text || !this.live()) return;
    // The pasted text lands on the typed line too (a Tab or escape sequence in it desyncs the tracker).
    this.updateTrackedLine(text);
    this.hooks.inputChanged?.(this);
    await this.write(text);
  }

  selectedCommand(): TerminalCommandRecord | null {
    const records = this.commandState?.records ?? [];
    if (!records.length) return null;
    const index = this.selectedCommandIndex >= 0 ? this.selectedCommandIndex : records.length - 1;
    return records[Math.max(0, Math.min(records.length - 1, index))] ?? null;
  }

  jumpToCommand(direction: -1 | 1): void {
    if (!this.live()) return;
    const records = this.commandState?.records ?? [];
    if (!this.terminal || !records.length) return;
    const current = this.selectedCommandIndex >= 0 ? this.selectedCommandIndex : records.length - 1;
    this.selectedCommandIndex = Math.max(0, Math.min(records.length - 1, current + direction));
    const record = records[this.selectedCommandIndex];
    const line = record?.startMarker ?? record?.outputStartMarker;
    if (typeof line === 'number') this.terminal.scrollToLine(line);
  }

  commandOutputText(record: TerminalCommandRecord): string {
    return this.terminal ? commandOutputText(this.terminal, record) : '';
  }

  /** Text near the viewport (or the retained output when no view is attached), for Quick Select. */
  visibleText(): string {
    return this.terminal ? visibleBufferText(this.terminal) : this.hooks.logs.get(this.session.sessionId).recent.toString();
  }

  // ---- shell integration ----------------------------------------------------------------------------

  private handleShellSequence(data: string): boolean {
    if (!this.live() || !this.commandState) return false;
    const marker = parseTerminalShellSequence(data);
    if (!marker) return false;
    this.commandState = reduceTerminalShellMarker(this.commandState, marker, this.cursorLine());
    this.selectedCommandIndex = this.commandState.records.length - 1;
    if (marker.kind === 'cwd' && marker.cwd) {
      this.shellCwdMarkerSeen = true;
      this.applyCwd(marker.cwd);
    }
    if (marker.kind === 'end') this.hooks.commandEnded(this.session.sessionId);
    // A new prompt invalidates the input anchor; the command-start marker (when the shell emits one) sits exactly
    // at the input start, so it re-anchors a line nothing has been typed on yet.
    if (marker.kind === 'prompt') this.dropInputAnchor();
    if (marker.kind === 'command' && this.currentInputText === '') {
      this.dropInputAnchor();
      this.captureInputAnchor();
    }
    return true;
  }

  applyCwd(cwd: string): void {
    if (!this.live() || !cwd) return;
    if (this.commandState) this.commandState = { ...this.commandState, cwd };
    this.hooks.patchSession(this.session.sessionId, { cwd });
  }
}
