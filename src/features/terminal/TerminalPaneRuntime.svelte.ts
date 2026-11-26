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
  /** Merge into the session list entry and into every runtime of that session. */
  patchSession(sessionId: string, patch: Partial<StackTerminalSession>): void;
  sessionEnded(sessionId: string): void;
  report(context: string, error: unknown): void;
}

const STARTUP_STILL_WAITING_MS = 1200;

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
    if (!this.live()) {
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
    if (!this.live() || !this.terminal || !this.fitAddon) return;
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
    const reduced = reduceTerminalInput(this.currentInputText, data);
    for (const submitted of reduced.submitted) {
      this.hooks.commandSubmitted(this.session.sessionId, submitted);
      if (this.commandState) {
        this.commandState = beginTerminalCommandRecord(this.commandState, submitted.trim(), this.cursorLine());
        this.selectedCommandIndex = this.commandState.records.length - 1;
      }
    }
    this.currentInputText = reduced.text;
  }

  private cursorLine(): number | undefined {
    const buffer = this.terminal?.buffer.active;
    return buffer ? buffer.baseY + buffer.cursorY : undefined;
  }

  selectCurrentInput(): void {
    if (!this.live() || !this.terminal || this.currentInputText.length === 0) return;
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
    this.currentInputText = '';
    this.terminal?.clearSelection();
    await this.write('\u007f'.repeat(length));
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
    if (text) await this.write(text);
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
    return true;
  }

  applyCwd(cwd: string): void {
    if (!this.live() || !cwd) return;
    if (this.commandState) this.commandState = { ...this.commandState, cwd };
    this.hooks.patchSession(this.session.sessionId, { cwd });
  }
}
