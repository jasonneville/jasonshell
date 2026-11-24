import { SvelteMap, SvelteSet } from 'svelte/reactivity';
import type { StackTerminalSession } from '../../lib/persistentTerminal';
import { TerminalPaneRuntime, type TerminalLifecycleState, type TerminalPaneHooks } from './TerminalPaneRuntime.svelte';
import type { TerminalSessionStore } from './TerminalSessionStore.svelte';
import { TerminalSessionLogs } from './terminalOutput';
import type { TerminalPaneModel } from './terminalPaneTree';
import { terminalTitleFor, type TerminalTitleInputs } from './terminalTitles';

export type TerminalPanelNotice = { lifecycle: TerminalLifecycleState; status: string };

/**
 * One runtime per pane (keyed by pane id), plus what outlives a runtime: the per-session output log
 * and the title inputs of sessions whose runtime is gone. A hidden tab's runtimes stay registered
 * (without a view) so returning to the tab resumes them; replaced or stopped ones are disposed here.
 */
export class TerminalRuntimeRegistry {
  readonly runtimes = new SvelteMap<string, TerminalPaneRuntime>();
  readonly logs = new TerminalSessionLogs();
  readonly manuallyRenamed = new SvelteSet<string>();
  private readonly titleSnapshots = new SvelteMap<string, TerminalTitleInputs>();
  private counter = 0;
  private hooks!: TerminalPaneHooks;

  constructor(
    private readonly store: TerminalSessionStore,
    private readonly events: { created(): void; forgotten(sessionId: string): void }
  ) {}

  bind(hooks: TerminalPaneHooks): void {
    this.hooks = hooks;
  }

  // ---- lookup ---------------------------------------------------------------------------------------

  active(): TerminalPaneRuntime | null {
    const runtime = this.runtimes.get(this.store.activePaneId) ?? null;
    return runtime && runtime.live() ? runtime : null;
  }

  forPane(pane: TerminalPaneModel): TerminalPaneRuntime | null {
    const runtime = this.runtimes.get(pane.paneId) ?? null;
    return runtime && runtime.sessionId === pane.sessionId ? runtime : null;
  }

  live(): TerminalPaneRuntime[] {
    return [...this.runtimes.values()].filter((runtime) => runtime.live());
  }

  noticeFor(pane: TerminalPaneModel): TerminalPanelNotice | null {
    const runtime = this.forPane(pane);
    if (!runtime || !runtime.live()) return null;
    if (runtime.lifecycle !== 'failed' && runtime.lifecycle !== 'exited') return null;
    return { lifecycle: runtime.lifecycle, status: runtime.status };
  }

  // ---- lifecycle ------------------------------------------------------------------------------------

  create(session: StackTerminalSession, paneId: string): TerminalPaneRuntime {
    this.counter += 1;
    this.events.created();
    const runtime = new TerminalPaneRuntime(session, paneId, `terminal-runtime-${this.counter.toString(36)}`, this.hooks);
    const previous = this.runtimes.get(paneId);
    if (previous && !previous.disposed) this.dispose(previous);
    this.runtimes.set(paneId, runtime);
    return runtime;
  }

  dispose(runtime: TerminalPaneRuntime): void {
    this.snapshotTitle(runtime);
    runtime.dispose();
    this.unregister(runtime);
  }

  /** Remove a runtime that was already retired/disposed by the caller. */
  unregister(runtime: TerminalPaneRuntime): void {
    if (this.runtimes.get(runtime.paneId) === runtime) this.runtimes.delete(runtime.paneId);
  }

  snapshotTitle(runtime: TerminalPaneRuntime): void {
    if (!runtime.disposed) this.titleSnapshots.set(runtime.sessionId, runtime.titleInputs());
  }

  disposeAll(): void {
    for (const runtime of [...this.runtimes.values()]) runtime.dispose();
    this.runtimes.clear();
  }

  /** The session is gone for good: drop everything retained for it. */
  forget(sessionId: string): void {
    this.store.forgetOwnership(sessionId);
    this.logs.delete(sessionId);
    this.titleSnapshots.delete(sessionId);
    this.manuallyRenamed.delete(sessionId);
    this.events.forgotten(sessionId);
  }

  /** Merge into the session list entry and into every live runtime of that session. */
  patchSession(sessionId: string, patch: Partial<StackTerminalSession>): void {
    this.store.patchSession(sessionId, patch);
    for (const runtime of this.runtimes.values()) if (runtime.sessionId === sessionId && !runtime.disposed) runtime.applySession(patch);
  }

  // ---- visible workbench ----------------------------------------------------------------------------

  ensureForPane(pane: TerminalPaneModel): TerminalPaneRuntime | null {
    const existing = this.runtimes.get(pane.paneId);
    if (existing && !existing.disposed && existing.sessionId === pane.sessionId) return existing;
    const session = this.store.sessions.find((item) => item.sessionId === pane.sessionId) ?? existing?.session ?? null;
    if (!session) return null;
    return this.create({ ...session, title: pane.title || session.title }, pane.paneId);
  }

  /** Bring every pane of the visible tree to life: view, replay and output stream. */
  restoreVisible(): void {
    for (const pane of this.store.panes) {
      const runtime = this.ensureForPane(pane);
      if (!runtime) continue;
      runtime.ensureView();
      runtime.replay();
      runtime.startStreaming();
    }
  }

  detachVisibleForHiddenTab(): void {
    this.store.saveCurrentWorkbench();
    const visiblePaneIds = new Set(this.store.panes.map((pane) => pane.paneId));
    for (const runtime of this.runtimes.values()) {
      if (visiblePaneIds.has(runtime.paneId) && !runtime.disposed) runtime.detachForHiddenTab();
    }
  }

  // ---- titles ---------------------------------------------------------------------------------------

  private titleInputsFor(sessionId: string): TerminalTitleInputs | null {
    for (const runtime of this.runtimes.values()) if (!runtime.disposed && runtime.sessionId === sessionId) return runtime.titleInputs();
    return this.titleSnapshots.get(sessionId) ?? null;
  }

  displayTitle(session: StackTerminalSession): string {
    return terminalTitleFor({
      profileTitle: session.title,
      renamed: this.manuallyRenamed.has(session.sessionId),
      sessionCwd: session.cwd,
      inputs: this.titleInputsFor(session.sessionId)
    });
  }

  paneTitle(pane: TerminalPaneModel): string {
    const session = this.store.sessions.find((item) => item.sessionId === pane.sessionId);
    if (session) return this.displayTitle(session);
    return terminalTitleFor({ profileTitle: pane.title, renamed: this.manuallyRenamed.has(pane.sessionId), inputs: this.titleInputsFor(pane.sessionId) });
  }
}
