import { tick } from 'svelte';
import {
  renameStackTerminal,
  startPersistentTerminal,
  startStackTerminal,
  stopStackTerminal,
  type StackTerminalSession
} from '../../lib/persistentTerminal';
import type { TerminalRuntimeRegistry, TerminalPanelNotice } from './TerminalRuntimeRegistry.svelte';
import type { TerminalSessionStore } from './TerminalSessionStore.svelte';
import { errorMessage } from './terminalErrors';
import {
  PRIMARY_PANE_ID,
  findPaneInDirection,
  flattenPaneTree,
  mapPaneTree,
  removePaneFromTree,
  replacePaneSessionInTree,
  splitPaneTreeAtLeaf,
  type TerminalFocusDirection,
  type TerminalPaneModel,
  type TerminalPaneTreeNode,
  type TerminalSplitDirection
} from './terminalPaneTree';
import {
  planActivateTerminalTabWorkbench,
  planCloseTerminalTabWorkbench,
  planCreateTerminalTabWorkbench
} from './terminalWorkbenchState';

export interface TerminalOperationsHost {
  readonly disposed: boolean;
  focusTerminal(): void;
  startTerminal(): Promise<void>;
}

type StopFailure = { error: unknown } | null;
type SessionOrigin = { cwd: string; profile: StackTerminalSession['profile'] };

/**
 * Tab, split, restart and stop operations. Each one changes the store (the model), then brings the
 * registry's runtimes in line. Async continuations re-check the workbench generation so a result
 * that arrives after the user moved on is stopped instead of attached.
 */
export class TerminalSessionOperations {
  /** The only visible notice when no pane exists (startup rejection, final Stop). Pane notices live on the panes. */
  notice = $state.raw<TerminalPanelNotice | null>(null);
  creatingSession = $state(false);
  private stopNoticeGeneration = 0;

  constructor(
    private readonly store: TerminalSessionStore,
    private readonly registry: TerminalRuntimeRegistry,
    private readonly host: TerminalOperationsHost
  ) {}

  /** A new attempt supersedes any pending "stopped" notice and clears the previous one. */
  beginAttempt(): void {
    this.stopNoticeGeneration += 1;
    this.notice = null;
  }

  // ---- pane and tab activation ----------------------------------------------------------------------

  activatePane(paneId: string): void {
    const store = this.store;
    store.activePaneId = paneId;
    if (store.panes.every((pane) => pane.focused === (pane.paneId === paneId))) return;
    store.setTree(mapPaneTree(store.tree, (pane) => ({ ...pane, focused: pane.paneId === paneId })), false);
  }

  focusNextPane(direction: 1 | -1 = 1): void {
    const panes = this.store.panes;
    if (!panes.length) return;
    const currentIndex = panes.findIndex((pane) => pane.paneId === this.store.activePaneId);
    const pane = panes[(Math.max(0, currentIndex) + direction + panes.length) % panes.length];
    if (!pane) return;
    this.activatePane(pane.paneId);
    this.host.focusTerminal();
  }

  focusPaneInDirection(direction: TerminalFocusDirection): void {
    const target = findPaneInDirection(this.store.tree, this.store.activePaneId, direction);
    if (!target) return;
    this.activatePane(target);
    this.host.focusTerminal();
  }

  /** Nearest leaf inside the closed pane's sibling subtree (the pane that will take over its space). */
  private siblingNeighbour(paneId: string): string | null {
    const find = (node: TerminalPaneTreeNode | null): string | null => {
      if (!node || node.kind === 'leaf') return null;
      const closedIsFirst = node.first.kind === 'leaf' && node.first.pane.paneId === paneId;
      const closedIsSecond = node.second.kind === 'leaf' && node.second.pane.paneId === paneId;
      if (closedIsFirst || closedIsSecond) {
        const sibling = closedIsFirst ? node.second : node.first;
        const ids = flattenPaneTree(sibling).map((pane) => pane.paneId);
        const direction: TerminalFocusDirection = node.direction === 'right'
          ? (closedIsFirst ? 'right' : 'left')
          : (closedIsFirst ? 'down' : 'up');
        const nearest = findPaneInDirection(this.store.tree, paneId, direction);
        return nearest && ids.includes(nearest) ? nearest : (ids[0] ?? null);
      }
      return find(node.first) ?? find(node.second);
    };
    return find(this.store.tree);
  }

  /** The tab's session is closing but its split stays: a remaining pane's session takes over the tab, at the same position. */
  private promoteSessionToTab(oldSessionId: string, newSessionId: string): void {
    const store = this.store;
    const tabIds = [...store.tabSessionIds].map((id) => (id === oldSessionId ? newSessionId : id));
    const paneOnly = [...store.paneOnlySessionIds].filter((id) => id !== newSessionId);
    store.replaceOwnership([...new Set(tabIds)], paneOnly);
    store.workbenches.delete(oldSessionId);
    if (store.activeTabSessionId === oldSessionId) store.activeTabSessionId = newSessionId;
    store.orderSessionsByTabIds([...store.tabSessionIds]);
  }

  /** The pane that takes focus when `paneId` closes: nearest left, up, right, then down. */
  private neighbourOf(paneId: string): string | null {
    const sibling = this.siblingNeighbour(paneId);
    if (sibling) return sibling;
    for (const direction of ['up', 'left', 'down', 'right'] as const) {
      const found = findPaneInDirection(this.store.tree, paneId, direction);
      if (found) return found;
    }
    return null;
  }

  activateTab(session: StackTerminalSession): void {
    const store = this.store;
    if (store.activeTabSessionId === session.sessionId) {
      this.host.focusTerminal();
      return;
    }
    store.saveCurrentWorkbench();
    store.ensureWorkbenchForTab(session);
    const plan = planActivateTerminalTabWorkbench({
      activeTabSessionId: store.activeTabSessionId,
      targetTabSessionId: session.sessionId,
      workbenches: store.workbenchList()
    });
    if (!plan.visibleTree || !plan.activeTabSessionId) return;
    this.registry.detachVisibleForHiddenTab();
    store.activeTabSessionId = plan.activeTabSessionId;
    store.activePaneId = plan.activePaneId;
    store.setTree(plan.visibleTree);
    this.registry.restoreVisible();
    this.host.focusTerminal();
  }

  // ---- creating sessions ----------------------------------------------------------------------------

  /** Where a new session starts: the active pane's directory and profile. */
  origin(): SessionOrigin {
    const runtime = this.registry.active();
    return {
      cwd: runtime?.session.cwd || runtime?.commandState?.cwd || runtime?.selectedCommand()?.cwd || '',
      profile: runtime?.session.profile ?? 'windowsTerminal'
    };
  }

  private startSession(origin: SessionOrigin = this.origin()): Promise<StackTerminalSession> {
    if (!origin.cwd) return startPersistentTerminal();
    return startStackTerminal(origin.cwd, origin.profile, 'terminal-panel');
  }

  private async stopQuietly(sessionId: string, context: string): Promise<void> {
    await stopStackTerminal(sessionId).catch((error) => console.debug(context, error));
  }

  private discardLateSession(sessionId: string): void {
    this.registry.forget(sessionId);
    this.store.removeSession(sessionId);
  }

  async createTab(): Promise<void> {
    if (this.creatingSession) return;
    const store = this.store;
    this.stopNoticeGeneration += 1;
    this.creatingSession = true;
    const creationTabSessionId = store.currentWorkbenchTabSessionId(this.registry.active()?.sessionId ?? null);
    store.saveCurrentWorkbench(creationTabSessionId);
    try {
      const next = await this.startSession();
      store.markAsTab(next.sessionId);
      store.upsertSession(next);
      if (this.host.disposed) {
        await this.stopQuietly(next.sessionId, 'Persistent terminal stale tab cleanup unavailable');
        this.discardLateSession(next.sessionId);
        return;
      }
      const plan = planCreateTerminalTabWorkbench({
        activeTabSessionId: creationTabSessionId,
        tabSessionIds: store.tabSessionIds,
        paneOnlySessionIds: store.paneOnlySessionIds,
        workbenches: store.workbenchList(),
        nextSession: next,
        nextPaneId: store.nextPaneId()
      });
      store.replaceOwnership(plan.nextTabSessionIds, plan.nextPaneOnlySessionIds);
      store.replaceWorkbenches(plan.workbenches);
      store.orderSessionsByTabIds(plan.nextTabSessionIds);
      this.registry.detachVisibleForHiddenTab();
      store.activeTabSessionId = plan.activeTabSessionId;
      store.activePaneId = plan.activePaneId;
      store.setTree(plan.visibleTree);
      const pane = store.panes.find((item) => item.paneId === plan.activePaneId && item.sessionId === next.sessionId);
      const runtime = pane ? this.registry.ensureForPane(pane) : null;
      await tick();
      if (this.host.disposed) return;
      this.registry.restoreVisible();
      if (runtime?.live()) {
        runtime.ensureView();
        runtime.replay();
        runtime.scheduleFit();
        runtime.startStartupTimer();
      }
      this.host.focusTerminal();
    } catch (error) {
      console.error('Failed to create persistent terminal tab', error);
    } finally {
      this.creatingSession = false;
    }
  }

  private isSplitStale(generation: number, tabSessionId: string | null, target: TerminalPaneModel): boolean {
    if (this.host.disposed || generation !== this.store.generation) return true;
    if (this.store.currentWorkbenchTabSessionId(this.registry.active()?.sessionId ?? null) !== tabSessionId) return true;
    return !this.store.paneWithSession(target.paneId, target.sessionId);
  }

  async split(orientation: 'vertical' | 'horizontal'): Promise<void> {
    const store = this.store;
    if (!store.panes.length) await this.host.startTerminal();
    const direction: TerminalSplitDirection = orientation === 'vertical' ? 'right' : 'down';
    const target = store.panes.find((pane) => pane.paneId === store.activePaneId) ?? store.panes[0] ?? null;
    if (!target) return;
    const generation = store.generation;
    const tabSessionId = store.currentWorkbenchTabSessionId(this.registry.active()?.sessionId ?? null);
    const next = await this.startSession();
    if (this.isSplitStale(generation, tabSessionId, target)) {
      await this.stopQuietly(next.sessionId, 'Persistent terminal stale split cleanup unavailable');
      this.discardLateSession(next.sessionId);
      return;
    }
    store.markAsPaneOnly(next.sessionId);
    store.upsertSession(next);
    const pane: TerminalPaneModel = {
      paneId: store.nextPaneId(),
      sessionId: next.sessionId,
      title: next.title || `Session ${store.panes.length + 1}`,
      focused: true
    };
    store.activePaneId = pane.paneId;
    store.setTree(splitPaneTreeAtLeaf(store.tree, target.paneId, pane, direction));
    const runtime = this.registry.create(next, pane.paneId);
    await tick();
    if (!runtime.live()) return;
    runtime.ensureView();
    runtime.replay();
    runtime.scheduleFit();
    runtime.startStartupTimer();
    runtime.startStreaming();
    this.host.focusTerminal();
  }

  async renameActive(): Promise<void> {
    const session = this.registry.active()?.session;
    if (!session) return;
    const title = window.prompt('Rename terminal session', this.registry.displayTitle(session));
    if (!title) return;
    const renamed = await renameStackTerminal(session.sessionId, title);
    this.registry.manuallyRenamed.add(renamed.sessionId);
    this.registry.patchSession(renamed.sessionId, { title: renamed.title });
    this.store.setTree(
      mapPaneTree(this.store.tree, (pane) => (pane.sessionId === renamed.sessionId ? { ...pane, title: renamed.title || title } : pane)),
      false
    );
  }

  // ---- stopping and restarting ----------------------------------------------------------------------

  private stopAndForget(sessionIds: readonly string[]): Promise<StopFailure[]> {
    const stopped = new Set(sessionIds);
    if (!stopped.size) return Promise.resolve([]);
    for (const runtime of [...this.registry.runtimes.values()]) if (stopped.has(runtime.sessionId)) this.registry.dispose(runtime);
    this.store.sessions = this.store.sessions.filter((item) => !stopped.has(item.sessionId));
    for (const sessionId of stopped) this.registry.forget(sessionId);
    return Promise.all(
      [...stopped].map((sessionId) =>
        stopStackTerminal(sessionId)
          .then((): StopFailure => null)
          .catch((error: unknown): StopFailure => {
            console.debug('Persistent terminal tab close unavailable', error);
            return { error };
          })
      )
    );
  }

  closeTab(sessionId: string): Promise<StopFailure[]> {
    const store = this.store;
    store.saveCurrentWorkbench();
    const plan = planCloseTerminalTabWorkbench({
      activeTabSessionId: store.activeTabSessionId,
      closeTabSessionId: sessionId,
      tabSessionIds: store.tabSessionIds,
      paneOnlySessionIds: store.paneOnlySessionIds,
      workbenches: store.workbenchList()
    });
    const closingActiveTab = store.activeTabSessionId === sessionId;
    store.replaceOwnership(plan.nextTabSessionIds, plan.nextPaneOnlySessionIds);
    store.replaceWorkbenches(plan.workbenches);
    if (closingActiveTab) {
      this.notice = null;
      store.activeTabSessionId = plan.activeTabSessionId;
      store.activePaneId = plan.activePaneId || PRIMARY_PANE_ID;
      store.setTree(plan.visibleTree, true, false);
      if (plan.visibleTree) {
        this.registry.restoreVisible();
        this.host.focusTerminal();
      }
    }
    const stopResult = this.stopAndForget(plan.stopBackendSessionIds.length ? plan.stopBackendSessionIds : [sessionId]);
    store.orderSessionsByTabIds(plan.nextTabSessionIds);
    return stopResult;
  }

  stopActive(): Promise<void> {
    return this.closePane(this.store.activePaneId);
  }

  /** Closes one pane (not necessarily the active one). Closing the active pane focuses its geometric neighbour. */
  async closePane(paneId: string): Promise<void> {
    const store = this.store;
    const pane = store.panes.find((item) => item.paneId === paneId);
    const runtime = this.registry.runtimes.get(paneId) ?? (!pane && paneId === store.activePaneId ? this.registry.active() : null);
    if (!runtime) return;
    const noticeGeneration = ++this.stopNoticeGeneration;
    this.notice = null;
    const sessionId = runtime.sessionId;
    const closingActive = runtime.paneId === store.activePaneId;
    let stopResult: Promise<StopFailure[]>;
    const isTabSession = store.tabSessionIds.has(sessionId);
    if (isTabSession && store.panes.length <= 1) {
      stopResult = this.closeTab(sessionId);
    } else {
      const neighbourId = this.neighbourOf(runtime.paneId);
      if (isTabSession) {
        const promoted = store.panes.find((item) => item.paneId === neighbourId) ?? store.panes.find((item) => item.paneId !== paneId);
        if (promoted) this.promoteSessionToTab(sessionId, promoted.sessionId);
      }
      store.setTree(removePaneFromTree(store.tree, runtime.paneId));
      stopResult = this.stopAndForget([sessionId]);
      if (!store.panes.length) {
        const next = store.visibleTabs.find((item) => item.running) ?? store.visibleTabs[0] ?? null;
        if (next) this.activateTab(next);
      } else if (closingActive) {
        this.activatePane(neighbourId ?? store.panes[0].paneId);
        this.host.focusTerminal();
      }
    }
    const generation = store.generation;
    const results = await stopResult;
    if (this.host.disposed || noticeGeneration !== this.stopNoticeGeneration || generation !== store.generation || store.tree || this.registry.active()) return;
    // Only the final Stop reports: a failed backend stop is an alert, a confirmed one is a status.
    const failure = results.find((result): result is { error: unknown } => result !== null);
    this.notice = failure
      ? { lifecycle: 'failed', status: errorMessage(failure.error, 'Terminal failed to stop') }
      : { lifecycle: 'exited', status: 'Terminal stopped' };
  }

  async restart(): Promise<void> {
    this.stopNoticeGeneration += 1;
    const runtime = this.registry.active();
    if (!runtime) {
      await this.host.startTerminal();
      return;
    }
    const store = this.store;
    const oldSessionId = runtime.sessionId;
    const wasPaneOnly = store.paneOnlySessionIds.has(oldSessionId);
    const paneId = runtime.paneId;
    const oldTitle = store.panes.find((pane) => pane.paneId === paneId)?.title;
    const generation = store.generation;
    const origin = this.origin();
    const stale = () => this.host.disposed || generation !== store.generation || !store.paneWithSession(paneId, oldSessionId);
    const clearOld = () => {
      store.removeSession(oldSessionId);
      this.registry.forget(oldSessionId);
    };
    // Late events must not reach the old runtime, but its view stays up while the old session stops.
    this.registry.snapshotTitle(runtime);
    runtime.retire();
    await this.stopQuietly(oldSessionId, 'Persistent terminal restart stop unavailable');
    runtime.dispose();
    this.registry.unregister(runtime);
    if (stale()) {
      clearOld();
      return;
    }
    const next = await this.startSession(origin);
    if (stale()) {
      await this.stopQuietly(next.sessionId, 'Persistent terminal stale restart cleanup unavailable');
      this.discardLateSession(next.sessionId);
      clearOld();
      return;
    }
    clearOld();
    if (wasPaneOnly) {
      store.markAsPaneOnly(next.sessionId);
    } else {
      store.markAsTab(next.sessionId);
      store.workbenches.delete(oldSessionId);
      store.activeTabSessionId = next.sessionId;
    }
    const title = oldTitle || next.title;
    const nextRuntime = this.registry.create({ ...next, title }, paneId);
    store.setTree(replacePaneSessionInTree(store.tree, paneId, next.sessionId, title || 'Terminal'));
    store.upsertSession(next);
    store.activePaneId = paneId;
    nextRuntime.startStartupTimer();
    nextRuntime.startStreaming();
  }
}
