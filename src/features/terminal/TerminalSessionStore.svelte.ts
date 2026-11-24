import { SvelteMap, SvelteSet } from 'svelte/reactivity';
import type { StackTerminalSession } from '../../lib/persistentTerminal';
import {
  PRIMARY_PANE_ID,
  createPaneId,
  flattenPaneTree,
  type TerminalPaneModel,
  type TerminalPaneTreeNode
} from './terminalPaneTree';
import { flattenTerminalWorkbenchSessionIds, type TerminalTabWorkbenchSummary } from './terminalWorkbenchState';

/**
 * The session/tab/split model of the terminal panel, with no xterm and no IPC.
 *
 * A session is either a tab (whole-page workbench) or pane-only (a split inside a tab's tree). Each
 * tab keeps its own pane tree in `workbenches`; `tree` is the one currently shown.
 */
export class TerminalSessionStore {
  sessions = $state.raw<StackTerminalSession[]>([]);
  tabSessionIds = new SvelteSet<string>();
  paneOnlySessionIds = new SvelteSet<string>();
  workbenches = new SvelteMap<string, TerminalTabWorkbenchSummary>();
  activeTabSessionId = $state<string | null>(null);
  tree = $state.raw<TerminalPaneTreeNode | null>(null);
  activePaneId = $state(PRIMARY_PANE_ID);
  /** Bumped whenever the visible tree is replaced by a different workbench; guards async continuations. */
  generation = 0;

  panes = $derived(flattenPaneTree(this.tree));
  visibleTabs = $derived(
    this.sessions.filter((item) => this.tabSessionIds.has(item.sessionId) && !this.paneOnlySessionIds.has(item.sessionId))
  );
  splitOrientation = $derived<'single' | 'mixed'>(this.panes.length > 1 ? 'mixed' : 'single');

  nextPaneId(): string {
    return createPaneId(!this.panes.length && !this.tree);
  }

  workbenchList(): TerminalTabWorkbenchSummary[] {
    return [...this.workbenches.values()];
  }

  replaceWorkbenches(next: TerminalTabWorkbenchSummary[]): void {
    this.workbenches.clear();
    for (const workbench of next) this.workbenches.set(workbench.tabSessionId, workbench);
  }

  saveCurrentWorkbench(tabSessionId: string | null = this.activeTabSessionId): void {
    if (!tabSessionId || !this.tree) return;
    this.workbenches.set(tabSessionId, { tabSessionId, tree: this.tree, activePaneId: this.activePaneId });
  }

  setTree(next: TerminalPaneTreeNode | null, bumpGeneration = true, saveWorkbench = true): void {
    this.tree = next;
    if (bumpGeneration) this.generation += 1;
    if (saveWorkbench) this.saveCurrentWorkbench();
  }

  ensureWorkbenchForTab(session: StackTerminalSession): TerminalTabWorkbenchSummary {
    const existing = this.workbenches.get(session.sessionId);
    if (existing) return existing;
    const paneId = this.nextPaneId();
    const workbench: TerminalTabWorkbenchSummary = {
      tabSessionId: session.sessionId,
      tree: { kind: 'leaf', pane: { paneId, sessionId: session.sessionId, title: session.title || 'Terminal', focused: true } },
      activePaneId: paneId
    };
    this.workbenches.set(session.sessionId, workbench);
    return workbench;
  }

  // ---- ownership ------------------------------------------------------------------------------------

  isTab(sessionId: string): boolean {
    return this.tabSessionIds.has(sessionId) && !this.paneOnlySessionIds.has(sessionId);
  }

  markAsTab(sessionId: string): void {
    this.paneOnlySessionIds.delete(sessionId);
    this.tabSessionIds.add(sessionId);
  }

  markAsPaneOnly(sessionId: string): void {
    this.tabSessionIds.delete(sessionId);
    this.paneOnlySessionIds.add(sessionId);
  }

  replaceOwnership(tabSessionIds: readonly string[], paneOnlySessionIds: readonly string[]): void {
    this.tabSessionIds.clear();
    for (const id of tabSessionIds) this.tabSessionIds.add(id);
    this.paneOnlySessionIds.clear();
    for (const id of paneOnlySessionIds) this.paneOnlySessionIds.add(id);
  }

  forgetOwnership(sessionId: string): void {
    this.tabSessionIds.delete(sessionId);
    this.paneOnlySessionIds.delete(sessionId);
  }

  /** The tab whose workbench is on screen (falls back to a running or first tab). */
  currentWorkbenchTabSessionId(activeSessionId: string | null): string | null {
    if (this.activeTabSessionId && this.isTab(this.activeTabSessionId)) return this.activeTabSessionId;
    if (activeSessionId && this.isTab(activeSessionId)) return activeSessionId;
    const tabs = this.visibleTabs;
    return tabs.find((item) => item.running)?.sessionId ?? tabs[0]?.sessionId ?? null;
  }

  // ---- sessions -------------------------------------------------------------------------------------

  upsertSession(session: StackTerminalSession): void {
    this.sessions = [...this.sessions.filter((item) => item.sessionId !== session.sessionId), session];
  }

  removeSession(sessionId: string): void {
    this.sessions = this.sessions.filter((item) => item.sessionId !== sessionId);
  }

  patchSession(sessionId: string, patch: Partial<StackTerminalSession>): void {
    if (!this.sessions.some((item) => item.sessionId === sessionId)) return;
    this.sessions = this.sessions.map((item) => (item.sessionId === sessionId ? { ...item, ...patch } : item));
  }

  orderSessionsByTabIds(tabSessionIds: readonly string[]): void {
    const order = new Map(tabSessionIds.map((sessionId, index) => [sessionId, index]));
    this.sessions = [...this.sessions].sort((left, right) => {
      const leftOrder = order.get(left.sessionId);
      const rightOrder = order.get(right.sessionId);
      if (leftOrder !== undefined && rightOrder !== undefined) return leftOrder - rightOrder;
      if (leftOrder !== undefined) return -1;
      if (rightOrder !== undefined) return 1;
      return 0;
    });
  }

  /** Reconcile with the backend's list: adopt unknown sessions as tabs, drop what no longer exists. */
  applyBackendList(backend: StackTerminalSession[]): void {
    const backendIds = new Set(backend.map((item) => item.sessionId));
    const known = new Set([...this.tabSessionIds, ...this.paneOnlySessionIds]);
    for (const item of backend) if (!known.has(item.sessionId)) this.tabSessionIds.add(item.sessionId);
    for (const id of [...this.tabSessionIds]) if (!backendIds.has(id)) this.tabSessionIds.delete(id);
    for (const id of [...this.paneOnlySessionIds]) if (!backendIds.has(id)) this.paneOnlySessionIds.delete(id);
    for (const [tabSessionId, workbench] of [...this.workbenches]) {
      const alive = backendIds.has(tabSessionId) && flattenTerminalWorkbenchSessionIds(workbench.tree).every((id) => backendIds.has(id));
      if (!alive) this.workbenches.delete(tabSessionId);
    }
    if (this.activeTabSessionId && !this.tabSessionIds.has(this.activeTabSessionId)) this.activeTabSessionId = null;
    this.sessions = backend;
  }

  paneWithSession(paneId: string, sessionId: string): TerminalPaneModel | undefined {
    return this.panes.find((pane) => pane.paneId === paneId && pane.sessionId === sessionId);
  }
}
