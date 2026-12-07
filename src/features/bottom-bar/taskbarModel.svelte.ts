import { stateFeed } from '../../lib/stateFeed.svelte';
import { readStringList, reconcileStringList, uiState } from '../../lib/uiState';
import type { PinnedTaskbarLauncher } from '../../lib/taskbarLaunchers';
import { orderTaskbarLaunchers, preserveExplorerTaskbarPins, reconcileTaskbarLauncherOrder } from '../../lib/taskbarPins';
import { buildTaskWindowGroups, type TaskWindowGroup } from '../../lib/taskbarGroups';
import { taskWindowLabel } from '../../lib/taskbarUi';
import {
  activateTaskWindow,
  normalizeTaskbarWindow,
  requestTaskbarWindowsRefresh,
  type TaskbarWindow
} from '../../lib/taskbarWindows';

function sameTaskbarWindow(a: TaskbarWindow, b: TaskbarWindow): boolean {
  const keys = Object.keys(a) as Array<keyof TaskbarWindow>;
  if (keys.length !== Object.keys(b).length) return false;
  return keys.every((key) => a[key] === b[key]);
}

function sameTaskbarWindows(a: TaskbarWindow[], b: TaskbarWindow[]): boolean {
  return a.length === b.length && a.every((window, index) => sameTaskbarWindow(window, b[index]));
}

export type TaskbarModelDeps = {
  hidePreview(): Promise<void>;
  /** Re-measure the strip; `afterRender` waits for the DOM to reflect the new windows first. */
  updateOverflow(afterRender: boolean): void;
  /** The window list changed: groups after this snapshot (the gallery reconciles against them). */
  windowsChanged(groups: TaskWindowGroup[]): void;
};

/**
 * Open task windows, their group order and the pinned launchers. Both lists follow the Rust
 * `taskbar-windows` and `taskbar-launchers` feeds: Rust refreshes itself (native hooks, its watchdog and
 * after every window action), so nothing here pulls or polls.
 */
export class TaskbarModel {
  openWindows = $state.raw<TaskbarWindow[]>([]);
  groupOrder = $state.raw<string[]>([]);
  message = $state('Loading open windows…');
  activatingHwnd = $state<string | null>(null);
  groups = $derived(buildTaskWindowGroups(this.openWindows, this.groupOrder));
  launchers: PinnedTaskbarLauncher[] = [];
  #launcherOrder = readStringList('launcherOrder');
  #explorerLaunchers: PinnedTaskbarLauncher[] | null = null;
  #hasWindows = false;
  #activationSequence = 0;
  readonly #windowsFeed = stateFeed('taskbar-windows');
  readonly #deps: TaskbarModelDeps;

  constructor(deps: TaskbarModelDeps) {
    this.#deps = deps;
  }

  /** What the strip shows when it has no window group: Rust's failure, or the last status message. */
  get fallbackMessage(): string {
    const feed = this.#windowsFeed;
    const failed = feed.error !== null || feed.status === 'error' || feed.status === 'closed';
    return failed && feed.value === undefined ? 'Open windows unavailable' : this.message;
  }

  /** Follow both feeds (and the launcher order in the UI state); returns the release. */
  start(): () => void {
    const windows = this.#windowsFeed;
    const launchers = stateFeed('taskbar-launchers');
    const stopWindows = windows.onSnapshot((snapshot) => this.applyWindows(snapshot.windows));
    const stopLaunchers = launchers.onSnapshot((list) => this.applyLaunchers(list));
    // The confirmed order (Rust) replaces the first-paint copy once the UI state arrives or changes.
    const stopOrder = uiState().subscribe((_snapshot, changed) => {
      if (changed.has('launcherOrder')) this.#reapplyOrder();
    });
    const releaseWindows = windows.start();
    const releaseLaunchers = launchers.start();
    return () => {
      stopWindows();
      stopLaunchers();
      stopOrder();
      releaseWindows();
      releaseLaunchers();
    };
  }

  /**
   * Apply a feed snapshot of the open windows and return the new groups. A frame equal to what the strip already
   * shows (optimistic activation included) changes nothing: no regroup, overflow re-measure or gallery refresh.
   */
  applyWindows(windows: TaskbarWindow[]): TaskWindowGroup[] {
    const nextWindows = windows.map(normalizeTaskbarWindow);
    if (this.#hasWindows && sameTaskbarWindows(this.openWindows, nextWindows)) return this.groups;
    const nextGroups = buildTaskWindowGroups(nextWindows, this.groupOrder);
    this.openWindows = nextWindows;
    this.groupOrder = nextGroups.map((group) => group.key);
    if (!this.#hasWindows) {
      this.#hasWindows = true;
      this.message = nextWindows.length ? 'Open task windows' : 'No open task windows';
    }
    this.#deps.updateOverflow(true);
    this.#deps.windowsChanged(nextGroups);
    return nextGroups;
  }

  /** Mirror a toggle locally so the tile reacts before the native call returns; Rust's next frame replaces it. */
  #applyOptimisticActivation(taskWindow: TaskbarWindow) {
    this.openWindows = this.openWindows.map((window) => ({
      ...window,
      isActive: window.hwnd === taskWindow.hwnd ? !taskWindow.isActive : false,
      isMinimized: window.hwnd === taskWindow.hwnd ? taskWindow.isActive : window.isMinimized
    }));
  }

  /**
   * Activate (or minimize, when already active). The tile changes in the same frame; the native call and the
   * preview hide run in parallel. Clicks are never dropped: the activation lane keeps only the latest request.
   */
  async toggleWindow(taskWindow: TaskbarWindow) {
    // The tile the user clicked may already have been flipped by an earlier click: act on the current state.
    const current = this.openWindows.find((item) => item.hwnd === taskWindow.hwnd) ?? taskWindow;
    const sequence = ++this.#activationSequence;
    this.activatingHwnd = current.hwnd;
    this.#applyOptimisticActivation(current);
    void this.#deps.hidePreview();
    try {
      await activateTaskWindow(current.hwnd, current.isActive);
      void requestTaskbarWindowsRefresh().catch((error) => console.warn('Taskbar window refresh request failed', error));
      this.message = 'Window toggled';
    } catch (error) {
      console.error(`Failed to focus task window ${current.hwnd}`, error);
      this.message = `Window focus unavailable for ${taskWindowLabel(current)}`;
      // Drop the optimistic guess: Rust republishes the real state.
      void requestTaskbarWindowsRefresh().catch((error) => console.warn('Taskbar window refresh request failed', error));
    } finally {
      if (this.#activationSequence === sequence) this.activatingHwnd = null;
    }
  }

  /** Apply a feed snapshot of the pinned launchers (Explorer's pins, in the saved order). */
  applyLaunchers(explorerLaunchers: PinnedTaskbarLauncher[]) {
    this.#explorerLaunchers = explorerLaunchers;
    this.#launcherOrder = readStringList('launcherOrder');
    const nextLaunchers = preserveExplorerTaskbarPins(explorerLaunchers);
    this.#launcherOrder = reconcileTaskbarLauncherOrder(this.#launcherOrder, nextLaunchers);
    // The list to store is derived when the write runs, from what Rust holds then (see `reconcileStringList`): a write
    // queued behind a newer order frame changes nothing, so reacting to the order's own frame cannot loop.
    void reconcileStringList('launcherOrder', (current) => reconcileTaskbarLauncherOrder(current, nextLaunchers)).catch((error) => {
      console.warn('Launcher order could not be saved; the order stays for this session', error);
    });
    this.launchers = orderTaskbarLaunchers(nextLaunchers, this.#launcherOrder);
  }

  /** The saved order changed (another window saved it, or Rust's copy arrived): order the same launchers again. */
  #reapplyOrder() {
    if (this.#explorerLaunchers) this.applyLaunchers(this.#explorerLaunchers);
  }
}
