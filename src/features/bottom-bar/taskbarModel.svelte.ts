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

  /** Apply a feed snapshot of the open windows and return the new groups. */
  applyWindows(windows: TaskbarWindow[]): TaskWindowGroup[] {
    const nextWindows = windows.map(normalizeTaskbarWindow);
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

  /** Mirror a toggle locally so the tile reacts before the next snapshot arrives. */
  #applyOptimisticActivation(taskWindow: TaskbarWindow) {
    this.openWindows = this.openWindows.map((window) => ({
      ...window,
      isActive: window.hwnd === taskWindow.hwnd ? !taskWindow.isActive : false,
      isMinimized: window.hwnd === taskWindow.hwnd ? taskWindow.isActive : window.isMinimized
    }));
  }

  async toggleWindow(taskWindow: TaskbarWindow) {
    if (this.activatingHwnd) return;
    this.activatingHwnd = taskWindow.hwnd;
    await this.#deps.hidePreview();
    try {
      await activateTaskWindow(taskWindow.hwnd, taskWindow.isActive);
      this.#applyOptimisticActivation(taskWindow);
      void requestTaskbarWindowsRefresh().catch((error) => console.warn('Taskbar window refresh request failed', error));
      this.message = 'Window toggled';
    } catch (error) {
      console.error(`Failed to focus task window ${taskWindow.hwnd}`, error);
      this.message = `Window focus unavailable for ${taskWindowLabel(taskWindow)}`;
      // Drop the optimistic guess: Rust republishes the real state.
      void requestTaskbarWindowsRefresh().catch((error) => console.warn('Taskbar window refresh request failed', error));
    } finally {
      this.activatingHwnd = null;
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
