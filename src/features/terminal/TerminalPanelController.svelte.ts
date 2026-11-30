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
import { TerminalCommandActions } from './TerminalCommandActions';
import type { TerminalPaneRuntime, TerminalPaneHooks } from './TerminalPaneRuntime.svelte';
import { TerminalRuntimeRegistry, type TerminalPanelNotice } from './TerminalRuntimeRegistry.svelte';
import { TerminalSessionOperations } from './TerminalSessionOperations.svelte';
import { TerminalSessionStore } from './TerminalSessionStore.svelte';
import { TerminalUiState } from './TerminalUiState.svelte';
import { buildTerminalActionState } from './terminalActionState';
import { getTerminalAction, terminalActions, type TerminalActionId, type TerminalActionState } from './terminalActions';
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
const OUTSIDE_POINTER_SAFE_SELECTOR = '.terminal-toolbar, .terminal-toolbar-menu, .terminal-panel-context-menu, .terminal-search, .terminal-quick-select';
const TOOLBAR_MENU_ACTIONS: readonly TerminalActionId[] = ['search', 'newSession', 'renameSession', 'splitHorizontal', 'splitVertical', 'closePane', 'openCwdInFiles', 'openExternalTerminalHere', 'restartTerminal', 'stopTerminal'];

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
  readonly toolbarMenuActions = terminalActions.filter((action) => TOOLBAR_MENU_ACTIONS.includes(action.id));

  fontSize = $state(TERMINAL_DEFAULT_FONT_SIZE);
  private selectionRevision = $state(0);

  private readonly topBar = new TopBarTerminalActivity();
  private transport!: TerminalTransport;
  private disposedFlag = true;
  private startPromise: Promise<void> | null = null;
  private idleTimer: number | null = null;
  private fitTimer: number | null = null;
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
      patchSession: (sessionId, patch) => this.registry.patchSession(sessionId, patch),
      sessionEnded: (sessionId) => this.store.patchSession(sessionId, { running: false }),
      report: reportTerminalError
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
    this.scheduleIdlePrewarm();
    return () => this.dispose();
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
    this.ui.contextMenu = { x: position.x, y: position.y };
    this.ui.actionMenuOpen = false;
    this.ui.recentMenuOpen = false;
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
