import { EVENTS } from '../../ipc/events.js';
import { tick } from 'svelte';
import { listenHere, subscribeAll } from '../../ipc/subscriptions';
import { positionScrollableContextMenuInViewport } from '../../lib/contextMenuPosition';
import { addShellPreferencesChangeListener, getInitialShellPreferences } from '../../lib/shellPreferences';
import {
  listStackTerminals,
  resizeStackTerminal,
  startPersistentTerminal,
  writeStackTerminal,
  type StackTerminalSession
} from '../../lib/persistentTerminal';
import { hideTerminalPanel, readTerminalHistory } from '../../lib/terminalPanel';
import { TerminalCommandActions } from './TerminalCommandActions';
import type { TerminalPaneRuntime, TerminalPaneHooks } from './TerminalPaneRuntime.svelte';
import { TerminalRuntimeRegistry, type TerminalPanelNotice } from './TerminalRuntimeRegistry.svelte';
import { TerminalSessionOperations } from './TerminalSessionOperations.svelte';
import { TerminalSessionStore } from './TerminalSessionStore.svelte';
import { TerminalUiState } from './TerminalUiState.svelte';
import { buildTerminalActionState } from './terminalActionState';
import { buildTerminalSuggestions, stepSuggestionIndex, type TerminalSuggestion } from './terminalAutocomplete';
import { recentTerminalCommands, recentTerminalDirectories } from './terminalHistory';
import { getTerminalAction, type TerminalActionId, type TerminalActionState } from './terminalActions';
import { errorMessage, reportTerminalError } from './terminalErrors';
import { clampTerminalFontSize, TERMINAL_DEFAULT_FONT_SIZE } from './terminalInput';
import { handleTerminalKey, type TerminalKeyActions, type TerminalPaneActionId } from './terminalKeyHandler';
import {
  formatTerminalChord,
  normalizeTerminalKeybindings,
  type TerminalKeybindingId,
  type TerminalKeybindings
} from './terminalKeybindings';
import {
  PRIMARY_PANE_ID,
  createPaneId,
  removePaneFromTree,
  splitPaneTreeAtLeaf,
  type TerminalFocusDirection,
  type TerminalPaneModel
} from './terminalPaneTree';
import type { TerminalQuickSelectTarget } from './terminalQuickSelect';
import { TopBarTerminalActivity } from './terminalTopBarActivity';
import { createChannelTransport, type TerminalTransport } from './terminalTransport';

export type { TerminalPanelNotice };

export const TERMINAL_PANEL_OPEN_EVENT = EVENTS.terminalPanelOpen;
export const TERMINAL_IDLE_PREWARM_DELAY_MS = 5_000;
const POST_OPEN_FIT_RETRY_MS = 60;
// Menu triggers are safe so a press on an open menu's trigger toggles it instead of closing then reopening.
const OUTSIDE_POINTER_SAFE_SELECTOR = '.terminal-toolbar, .terminal-toolbar-menu, .terminal-menu-trigger, .terminal-panel-context-menu, .terminal-search, .terminal-quick-select, .terminal-autocomplete';
const SESSION_HISTORY_LIMIT = 100;

const ACTION_KEYBINDINGS: Partial<Record<TerminalActionId, TerminalKeybindingId>> = {
  splitVertical: 'splitRight',
  splitHorizontal: 'splitDown',
  closePane: 'closePane'
};

export type TerminalStartupIntent = 'idle-prewarm' | 'first-open' | 'user-action';

/**
 * The terminal panel: startup and idle prewarm, panel open/fit/zoom, menus and the action table.
 * Sessions, tabs and splits are in the store and operations; one runtime per pane is in the registry.
 * Views read this object and hold no terminal logic of their own.
 */
export class TerminalPanelController implements TerminalKeyActions {
  readonly store = new TerminalSessionStore();
  readonly ui = new TerminalUiState();
  readonly commands: TerminalCommandActions;
  readonly registry: TerminalRuntimeRegistry;
  readonly operations: TerminalSessionOperations;

  fontSize = $state(TERMINAL_DEFAULT_FONT_SIZE);
  private selectionRevision = $state(0);
  /** Shell history file entries (newest first), loaded once per mount; empty when unavailable. */
  private persistedHistory = $state.raw<string[]>([]);
  private persistedHistoryRequested = false;
  private persistedHistoryLoad = 0;

  private readonly topBar = new TopBarTerminalActivity();
  private transport!: TerminalTransport;
  private disposedFlag = true;
  private startPromise: Promise<void> | null = null;
  private idleTimer: number | null = null;
  private fitTimer: number | null = null;
  /** A rail drag of the panel window is running (see setSizeGesture). */
  private sizeGestureActive = false;
  private releaseListeners: (() => void) | null = null;
  private releaseKeybindings: (() => void) | null = null;

  /** Effective pane keybindings; follows the shell preference live. */
  keybindings: TerminalKeybindings = $state.raw(normalizeTerminalKeybindings(getInitialShellPreferences().terminalKeybindings));

  constructor() {
    this.registry = new TerminalRuntimeRegistry(this.store, {
      created: () => {
        this.operations.notice = null;
      },
      forgotten: (sessionId) => {
        this.topBar.forget(sessionId);
        this.transport?.release(sessionId);
      }
    });
    this.operations = new TerminalSessionOperations(this.store, this.registry, this);
    this.commands = new TerminalCommandActions(this);
    const controller = this;
    const hooks: TerminalPaneHooks = {
      io: { resize: resizeStackTerminal, write: writeStackTerminal },
      get transport() { return controller.transport; },
      logs: this.registry.logs,
      isInTree: (paneId, sessionId) => this.store.paneWithSession(paneId, sessionId) !== undefined,
      fontSize: () => this.fontSize,
      handleKey: (runtime, event) => handleTerminalKey(this, runtime, event, reportTerminalError),
      outputObserved: (sessionId) => this.topBar.output(sessionId),
      commandSubmitted: (sessionId, text) => this.topBar.commandSubmitted(sessionId, text),
      commandEnded: (sessionId) => this.topBar.clear(sessionId, true),
      inputChanged: (runtime) => {
        if (runtime.currentInputText) this.loadPersistedHistory();
        this.ui.trackSuggestionInput(runtime.runtimeId, runtime.currentInputText, runtime.inputSynced && runtime.inputCursorAtEnd);
      },
      patchSession: (sessionId, patch) => this.registry.patchSession(sessionId, patch),
      sessionEnded: (sessionId) => this.store.patchSession(sessionId, { running: false }),
      report: reportTerminalError,
      fitDeferred: () => this.sizeGestureActive
    };
    this.registry.bind(hooks);
  }

  // ---- what views read ------------------------------------------------------------------------------

  actionState: TerminalActionState = $derived.by(() => {
    void this.selectionRevision;
    const runtime = this.activeRuntime;
    return buildTerminalActionState({
      activeSession: runtime?.session ?? null,
      hasTerminal: Boolean(runtime?.terminal),
      hasSelection: Boolean(runtime?.terminal?.hasSelection()),
      panes: this.store.panes,
      backendSessionCount: this.store.sessions.length,
      commandState: runtime?.commandState ?? null,
      selectedCommandIndex: runtime?.selectedCommandIndex ?? -1,
      detectedTargetCount: this.ui.quickSelectTargets.length,
      sessionCreationInFlight: this.operations.creatingSession
    });
  });

  /**
   * Autocomplete options for the active pane's typed line; empty whenever the dropdown must stay hidden:
   * no live pane, the line belongs to another pane, empty input, dismissed, another overlay open, or a
   * full-screen app on the alternate buffer (read on each recompute; xterm does not report it reactively).
   */
  suggestions: TerminalSuggestion[] = $derived.by(() => {
    const ui = this.ui;
    const runtime = this.activeRuntime;
    const input = ui.suggestionInput;
    if (!runtime || runtime.runtimeId !== ui.suggestionOwner || ui.suggestionsDismissed || !ui.suggestionInputSynced) return [];
    if (!input.trim() || ui.searchOpen || ui.quickSelectOpen || ui.contextMenu) return [];
    if (!runtime.live() || runtime.isAlternateBuffer()) return [];
    const commandState = runtime.commandState;
    return buildTerminalSuggestions({
      input,
      sessionHistory: recentTerminalCommands(commandState, SESSION_HISTORY_LIMIT).map((record) => record.commandText?.trim() ?? ''),
      persistedHistory: this.persistedHistory,
      recentDirectories: recentTerminalDirectories(commandState)
    });
  });

  get suggestionsOpen(): boolean {
    return this.suggestions.length > 0;
  }

  /** Highlighted option index, -1 for none; never past the end of the current list. */
  get suggestionIndex(): number {
    const index = this.ui.suggestionIndex;
    return index >= 0 && index < this.suggestions.length ? index : -1;
  }

  get suggestionHighlighted(): boolean {
    return this.suggestionIndex >= 0;
  }

  get panelNotice(): TerminalPanelNotice | null {
    return this.operations.notice;
  }

  get disposed(): boolean {
    return this.disposedFlag;
  }

  get activeRuntime(): TerminalPaneRuntime | null {
    return this.registry.active();
  }

  get activePaneId(): string {
    return this.store.activePaneId;
  }

  get quickSelectOpen(): boolean {
    return this.ui.quickSelectOpen;
  }

  get searchOpen(): boolean {
    return this.ui.searchOpen;
  }

  actionEnabled(id: TerminalActionId): boolean {
    return Boolean(getTerminalAction(id)?.isEnabled(this.actionState));
  }

  /** The active pane's working directory, '' when unknown. */
  get activeCwd(): string {
    return this.commands.effectiveCwd();
  }

  displayTitle(session: StackTerminalSession): string {
    return this.registry.displayTitle(session);
  }

  // ---- mount and teardown ---------------------------------------------------------------------------

  /** Wire listeners and schedule the idle prewarm. Returns the teardown. */
  mount(): () => void {
    this.disposedFlag = false;
    document.addEventListener('pointerdown', this.onOutsidePointer, true);
    window.addEventListener('focus', this.onWindowFocus);
    this.transport = createChannelTransport({
      observer: { sessionClosed: (sessionId, claimed) => this.onSessionClosed(sessionId, claimed) }
    });
    this.releaseListeners = subscribeAll([() => listenHere(TERMINAL_PANEL_OPEN_EVENT, () => this.handlePanelOpen())]);
    this.keybindings = normalizeTerminalKeybindings(getInitialShellPreferences().terminalKeybindings);
    this.releaseKeybindings?.();
    this.releaseKeybindings = addShellPreferencesChangeListener((preferences) => {
      this.keybindings = normalizeTerminalKeybindings(preferences.terminalKeybindings);
    });
    this.persistedHistory = [];
    this.persistedHistoryRequested = false;
    this.scheduleIdlePrewarm();
    return () => this.dispose();
  }

  /**
   * On the first typed character after mount or a panel (re)open, so mount and idle prewarm stay free of extra
   * IPC and a long-lived hidden window still picks up history written meanwhile. The previous list stays until
   * the new one arrives; a failure only means no shell-history suggestions (retried after the next open).
   */
  private loadPersistedHistory(): void {
    if (this.persistedHistoryRequested || this.disposedFlag) return;
    this.persistedHistoryRequested = true;
    const load = ++this.persistedHistoryLoad;
    void Promise.resolve()
      .then(() => readTerminalHistory())
      .then(
        (entries) => {
          if (this.disposedFlag || load !== this.persistedHistoryLoad || !Array.isArray(entries)) return;
          this.persistedHistory = entries.filter((entry) => typeof entry === 'string');
        },
        (error) => console.debug('Terminal shell history unavailable', error)
      );
  }

  /** The header close button: hides the panel window; sessions keep running. */
  hidePanel(): void {
    void Promise.resolve()
      .then(() => hideTerminalPanel())
      .catch((error) => reportTerminalError('Hiding the terminal panel failed', error));
  }

  private dispose(): void {
    this.disposedFlag = true;
    document.removeEventListener('pointerdown', this.onOutsidePointer, true);
    window.removeEventListener('focus', this.onWindowFocus);
    this.cancelIdlePrewarm();
    if (this.fitTimer !== null) window.clearTimeout(this.fitTimer);
    this.fitTimer = null;
    this.startPromise = null;
    this.registry.disposeAll();
    this.transport.dispose();
    this.releaseListeners?.();
    this.releaseListeners = null;
    this.releaseKeybindings?.();
    this.releaseKeybindings = null;
  }

  private readonly onWindowFocus = () => this.handlePanelOpen();

  private readonly onOutsidePointer = (event: PointerEvent) => {
    const target = event.target;
    if (!(target instanceof Element) || target.closest(OUTSIDE_POINTER_SAFE_SELECTOR)) return;
    this.ui.closeAll();
  };

  private onSessionClosed(sessionId: string, claimed: boolean): void {
    this.topBar.clear(sessionId);
    this.store.patchSession(sessionId, { running: false });
    if (!claimed) void this.refreshSessionList().catch((error) => reportTerminalError('Terminal session list refresh failed', error));
  }

  // ---- startup and prewarm --------------------------------------------------------------------------

  private scheduleIdlePrewarm(): void {
    if (this.disposedFlag || this.idleTimer !== null || this.startPromise || this.activeRuntime || this.store.sessions.length) return;
    this.idleTimer = window.setTimeout(() => {
      this.idleTimer = null;
      if (this.disposedFlag || this.activeRuntime || this.startPromise) return;
      void this.startTerminal('idle-prewarm');
    }, TERMINAL_IDLE_PREWARM_DELAY_MS);
  }

  private cancelIdlePrewarm(): void {
    if (this.idleTimer !== null) window.clearTimeout(this.idleTimer);
    this.idleTimer = null;
  }

  /** Starts (or joins the start of) the panel's first terminal. Prewarm creates the session without a view. */
  async startTerminal(intent: TerminalStartupIntent = 'user-action'): Promise<void> {
    this.cancelIdlePrewarm();
    if (this.startPromise) {
      await this.startPromise;
      if (intent !== 'idle-prewarm') this.handlePanelOpen();
      return;
    }
    this.startPromise = this.startTerminalOnce(intent).finally(() => {
      this.startPromise = null;
    });
    await this.startPromise;
  }

  private async startTerminalOnce(intent: TerminalStartupIntent): Promise<void> {
    this.operations.beginAttempt();
    const visible = intent !== 'idle-prewarm';
    try {
      await this.refreshSessionList();
      // Exited sessions stay listed as tabs, but opening the panel needs a live shell.
      const session = this.store.visibleTabs.find((candidate) => candidate.running) ?? (await startPersistentTerminal());
      this.store.markAsTab(session.sessionId);
      this.store.activeTabSessionId = session.sessionId;
      await this.refreshSessionList([session]);
      const runtime = this.ensurePrimaryPaneForSession(session);
      if (visible) runtime.ensureView();
      runtime.startStartupTimer();
      if (visible) this.handlePanelOpen();
      runtime.startStreaming();
      if (visible) this.focusTerminal();
    } catch (error) {
      const message = errorMessage(error, 'Terminal failed to start');
      this.operations.notice = { lifecycle: 'failed', status: message };
      const runtime = this.activeRuntime;
      if (runtime) {
        runtime.lifecycle = 'failed';
        runtime.status = message;
      }
      console.error('Failed to start persistent terminal', error);
    }
  }

  private ensurePrimaryPaneForSession(session: StackTerminalSession): TerminalPaneRuntime {
    const store = this.store;
    if (!store.activeTabSessionId) store.activeTabSessionId = session.sessionId;
    const existing = store.panes.find((pane) => pane.sessionId === session.sessionId);
    if (existing) {
      this.operations.activatePane(existing.paneId);
      const runtime = this.registry.runtimes.get(existing.paneId);
      if (runtime && runtime.live()) return runtime;
    }
    const pane: TerminalPaneModel = {
      paneId: store.tree ? createPaneId(false) : PRIMARY_PANE_ID,
      sessionId: session.sessionId,
      title: session.title || `Session ${store.panes.length + 1}`,
      focused: true
    };
    const previousActivePaneId = store.activePaneId;
    store.activePaneId = pane.paneId;
    if (!store.tree) {
      store.setTree({ kind: 'leaf', pane });
    } else {
      const targetPaneId = store.panes.some((item) => item.paneId === previousActivePaneId) ? previousActivePaneId : store.panes[0]?.paneId;
      store.setTree(splitPaneTreeAtLeaf(store.tree, targetPaneId ?? pane.paneId, pane, 'right'));
    }
    const runtime = this.registry.create(session, pane.paneId);
    store.saveCurrentWorkbench();
    return runtime;
  }

  /** Reconcile with the backend: adopt sessions another surface created, drop panes whose session is gone. */
  private async refreshSessionList(fallback: StackTerminalSession[] = []): Promise<void> {
    const active = this.activeRuntime?.session;
    const backend = await listStackTerminals('terminal-panel').catch(() => (fallback.length ? fallback : active ? [active] : []));
    this.store.applyBackendList(backend);
    for (const runtime of this.registry.live()) {
      const fresh = backend.find((item) => item.sessionId === runtime.sessionId);
      if (fresh) runtime.applySession(fresh);
    }
    const backendIds = new Set(backend.map((item) => item.sessionId));
    for (const pane of this.store.panes.filter((item) => !backendIds.has(item.sessionId))) {
      const runtime = this.registry.runtimes.get(pane.paneId);
      if (runtime) this.registry.dispose(runtime);
      this.store.setTree(removePaneFromTree(this.store.tree, pane.paneId));
    }
  }

  // ---- panel open, focus, fit and zoom --------------------------------------------------------------

  handlePanelOpen(): void {
    this.cancelIdlePrewarm();
    this.persistedHistoryRequested = false;
    if (!this.activeRuntime) void this.startTerminal('first-open').catch((error) => reportTerminalError('Terminal start failed', error));
    for (const runtime of this.registry.live()) {
      runtime.visibleResizeSettled = false;
      runtime.ensureView();
      runtime.replay();
    }
    void this.fitAfterPanelOpen();
  }

  private async fitAfterPanelOpen(): Promise<void> {
    await tick();
    if (this.disposedFlag) return;
    this.focusTerminal();
    await this.resizeAllVisible();
    if (this.disposedFlag) return;
    this.scheduleFitAll();
    if (this.fitTimer !== null) window.clearTimeout(this.fitTimer);
    this.fitTimer = window.setTimeout(() => {
      this.fitTimer = null;
      this.scheduleFitAll();
    }, POST_OPEN_FIT_RETRY_MS);
  }

  focusTerminal(): void {
    void tick().then(() => {
      if (!this.disposedFlag) this.activeRuntime?.focus();
    });
  }

  /**
   * The panel's rail drag started (`true`) or ended (`false`). While it runs every refit and PTY resize waits; at the
   * end each live pane forgets its last reported size and the visible panes refit and report once.
   */
  setSizeGesture(active: boolean): void {
    if (this.sizeGestureActive === active) return;
    this.sizeGestureActive = active;
    if (active || this.disposedFlag) return;
    for (const runtime of this.registry.live()) runtime.invalidateSize();
    void this.resizeAllVisible();
  }

  private resizeAllVisible(): Promise<unknown> {
    return Promise.all(this.registry.live().map((runtime) => runtime.fitQuietly()));
  }

  private scheduleFitAll(): void {
    for (const runtime of this.registry.live()) runtime.scheduleFit();
  }

  zoomFont(delta: number): void {
    const next = clampTerminalFontSize(this.fontSize + delta);
    if (next === this.fontSize) return;
    this.fontSize = next;
    for (const runtime of this.registry.live()) runtime.applyFontSize(next);
    void this.resizeAllVisible();
  }

  handleWheelZoom(event: WheelEvent): void {
    if (!event.ctrlKey) return;
    event.preventDefault();
    event.stopImmediatePropagation?.();
    event.stopPropagation();
    this.zoomFont(event.deltaY > 0 ? -1 : 1);
  }

  // ---- delegation used by views and by the key handler ----------------------------------------------

  activatePane(paneId: string): void {
    this.operations.activatePane(paneId);
  }

  focusNextPane(direction: 1 | -1 = 1): void {
    this.operations.focusNextPane(direction);
  }

  focusPaneInDirection(direction: TerminalFocusDirection): void {
    this.operations.focusPaneInDirection(direction);
  }

  /** Closes the given pane (the pane X button); closing the active pane focuses its neighbour. */
  closePane(paneId: string): void {
    void this.operations.closePane(paneId).catch((error) => reportTerminalError('Closing the terminal pane failed', error));
  }

  /** Key-handler entry for the pane actions that are also menu/toolbar actions. */
  runPaneAction(id: TerminalPaneActionId): void {
    void this.runAction(id);
  }

  /** Display text of the chord that triggers an action, '' when it has none. */
  shortcutFor(actionId: TerminalActionId): string {
    const keybindingId = ACTION_KEYBINDINGS[actionId];
    if (keybindingId) return formatTerminalChord(this.keybindings[keybindingId]);
    return getTerminalAction(actionId)?.shortcut ?? '';
  }

  activateTab(session: StackTerminalSession): void {
    this.operations.activateTab(session);
  }

  closeTabInBackground(sessionId: string): void {
    void this.operations.closeTab(sessionId).catch((error) => reportTerminalError('Closing the terminal tab failed', error));
  }

  // ---- pointer, menus, search, Quick Select ---------------------------------------------------------

  onPaneMouseDown(pane: TerminalPaneModel, event: MouseEvent): void {
    this.activatePane(pane.paneId);
    if (event.detail < 3) return;
    event.preventDefault();
    event.stopPropagation();
    void tick().then(() => this.activeRuntime?.selectCurrentInput());
  }

  openContextMenu(event: MouseEvent): void {
    event.preventDefault();
    const position = positionScrollableContextMenuInViewport(
      { x: event.clientX, y: event.clientY },
      { width: 210, height: 320 },
      { width: window.innerWidth, height: window.innerHeight },
      8
    );
    this.ui.closeHeaderMenu();
    this.ui.contextMenu = { x: position.x, y: position.y };
    this.ui.dismissSuggestions();
    this.selectionRevision += 1;
    this.activeRuntime?.terminal?.focus();
  }

  openSearch(): void {
    this.ui.openSearch();
  }

  closeSearch(): void {
    this.ui.searchOpen = false;
    this.ui.searchQuery = '';
    this.focusTerminal();
  }

  searchNext(): void {
    if (this.ui.searchQuery) this.activeRuntime?.findNext(this.ui.searchQuery);
  }

  searchPrevious(): void {
    if (this.ui.searchQuery) this.activeRuntime?.findPrevious(this.ui.searchQuery);
  }

  quickSelectTargetForKey(key: string): TerminalQuickSelectTarget | undefined {
    return this.ui.quickSelectTargets.find((candidate) => candidate.label === key);
  }

  closeQuickSelect(): void {
    this.ui.quickSelectOpen = false;
  }

  openQuickSelectTarget(target: TerminalQuickSelectTarget): void {
    void this.commands.openQuickSelectTarget(target);
  }

  copySelectedCommandOutput(): void {
    void this.commands.copySelectedCommandOutput();
  }

  // ---- autocomplete dropdown ------------------------------------------------------------------------

  moveSuggestion(delta: 1 | -1): void {
    const index = stepSuggestionIndex(this.suggestionIndex, delta, this.suggestions.length);
    this.ui.suggestionIndex = index;
    this.ui.suggestionHighlightSource = index >= 0 ? 'keyboard' : null;
  }

  highlightSuggestion(index: number): void {
    if (index < 0 || index >= this.suggestions.length) return;
    this.ui.suggestionIndex = index;
    this.ui.suggestionHighlightSource = 'pointer';
  }

  /** `run` (Enter) runs only a keyboard highlight; a row highlighted by hovering is filled in, never run. */
  acceptHighlightedSuggestion(options: { run?: boolean } = {}): void {
    const index = this.suggestionIndex;
    if (index < 0) return;
    const run = Boolean(options.run) && this.ui.suggestionHighlightSource === 'keyboard';
    this.acceptSuggestion(index, { run });
  }

  /**
   * Replaces the typed line with the option and closes the dropdown, keeping terminal focus. With `run` (Enter)
   * the line is also submitted; otherwise (Tab, click) it is only filled in.
   */
  acceptSuggestion(index: number, options: { run?: boolean } = {}): void {
    const suggestion = this.suggestions[index];
    const runtime = this.activeRuntime;
    if (!suggestion || !runtime) return;
    const done = options.run ? runtime.runInput(suggestion.text) : runtime.replaceInput(suggestion.text);
    done.catch((error) => reportTerminalError(options.run ? 'Running the terminal suggestion failed' : 'Inserting the terminal suggestion failed', error));
    // Hidden until the line changes again, so the accepted text does not reopen its own list.
    this.ui.dismissSuggestions();
    runtime.terminal?.focus();
  }

  dismissSuggestions(): void {
    this.ui.dismissSuggestions();
  }

  // ---- actions --------------------------------------------------------------------------------------

  /** Runs a menu/toolbar action. Never rejects: a failure is logged, not left unhandled. */
  runAction(id: TerminalActionId): Promise<void> {
    this.ui.closeAll();
    return this.dispatchAction(id).catch((error) => reportTerminalError(`Terminal action "${id}" failed`, error));
  }

  private async dispatchAction(id: TerminalActionId): Promise<void> {
    const operations = this.operations;
    const commands = this.commands;
    switch (id) {
      case 'copySelection': return commands.copySelection();
      case 'copyCommand': return commands.copySelectedCommand();
      case 'copyCommandOutput': return commands.copySelectedCommandOutput();
      case 'rerunCommand': return commands.rerunCommand();
      case 'search': return this.openSearch();
      case 'clear': return commands.clear();
      case 'paste': return commands.paste();
      case 'openCwdInFiles': return commands.openCwdInFiles();
      case 'openExternalTerminalHere': return commands.openExternalTerminalHere();
      case 'openInVscode': return commands.openCwdInVscode();
      case 'restartTerminal': return operations.restart();
      case 'stopTerminal':
      case 'closePane': return operations.closePane(this.store.activePaneId);
      case 'openDetectedTarget': {
        const target = this.ui.quickSelectTargets[0];
        return target ? commands.openQuickSelectTarget(target) : undefined;
      }
      case 'copyDetectedTarget': {
        const target = this.ui.quickSelectTargets[0];
        return target ? commands.copyQuickSelectTarget(target) : undefined;
      }
      case 'openGitWorkbench': return commands.rerunCommand('git status --short');
      case 'newSession': return operations.createTab();
      case 'renameSession': return operations.renameActive();
      case 'splitHorizontal': return operations.split('horizontal');
      case 'splitVertical': return operations.split('vertical');
      case 'focusNextPane': return operations.focusNextPane(1);
      case 'focusPreviousPane': return operations.focusNextPane(-1);
    }
  }
}
