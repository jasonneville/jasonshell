import { readStringList, saveStringList, uiState } from '../../lib/uiState';
import { listPinnedTaskbarLaunchers, type PinnedTaskbarLauncher } from '../../lib/taskbarLaunchers';
import { orderTaskbarLaunchers, preserveExplorerTaskbarPins, reconcileTaskbarLauncherOrder } from '../../lib/taskbarPins';
import { buildTaskWindowGroups, type TaskWindowGroup } from '../../lib/taskbarGroups';
import { taskWindowLabel } from '../../lib/taskbarUi';
import {
  activateTaskWindow,
  listOpenTaskWindows,
  normalizeTaskbarWindow,
  requestTaskbarWindowsRefresh,
  type TaskbarWindow
} from '../../lib/taskbarWindows';

export type TaskbarModelDeps = {
  hidePreview(): Promise<void>;
  /** Re-measure the strip; `afterRender` waits for the DOM to reflect the new windows first. */
  updateOverflow(afterRender: boolean): void;
};

/** Open task windows, their group order and the pinned launchers. */
export class TaskbarModel {
  openWindows = $state.raw<TaskbarWindow[]>([]);
  groupOrder = $state.raw<string[]>([]);
  message = $state('Loading open windows…');
  activatingHwnd = $state<string | null>(null);
  groups = $derived(buildTaskWindowGroups(this.openWindows, this.groupOrder));
  launchers: PinnedTaskbarLauncher[] = [];
  #launcherOrder = readStringList('launcherOrder');
  #lastSnapshotSequence = 0;
  readonly #deps: TaskbarModelDeps;

  constructor(deps: TaskbarModelDeps) {
    this.#deps = deps;
  }

  async refreshWindows() {
    try {
      const nextWindows = await listOpenTaskWindows();
      const nextGroups = buildTaskWindowGroups(nextWindows, this.groupOrder);
      this.openWindows = nextWindows;
      this.groupOrder = nextGroups.map((group) => group.key);
      this.message = nextWindows.length ? 'Open task windows' : 'No open task windows';
      this.#deps.updateOverflow(true);
    } catch (error) {
      console.error('Failed to load open task windows', error);
      this.openWindows = [];
      this.groupOrder = [];
      this.message = 'Open windows unavailable';
      this.#deps.updateOverflow(false);
    }
  }

  /** Apply a pushed snapshot; returns the new groups, or null when the snapshot is stale. */
  applySnapshot(payload: { sequence: number; windows: TaskbarWindow[] }): TaskWindowGroup[] | null {
    if (payload.sequence <= this.#lastSnapshotSequence) return null;
    this.#lastSnapshotSequence = payload.sequence;
    const nextWindows = payload.windows.map(normalizeTaskbarWindow);
    const nextGroups = buildTaskWindowGroups(nextWindows, this.groupOrder);
    this.openWindows = nextWindows;
    this.groupOrder = nextGroups.map((group) => group.key);
    this.#deps.updateOverflow(true);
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
      void requestTaskbarWindowsRefresh();
      this.message = 'Window toggled';
    } catch (error) {
      console.error(`Failed to focus task window ${taskWindow.hwnd}`, error);
      this.message = `Window focus unavailable for ${taskWindowLabel(taskWindow)}`;
      void this.refreshWindows();
    } finally {
      this.activatingHwnd = null;
    }
  }

  async loadLaunchers() {
    try {
      // The confirmed order (Rust) replaces the first-paint copy before reconciling.
      await uiState().load().then(() => { this.#launcherOrder = readStringList('launcherOrder'); }, () => undefined);
      const explorerLaunchers = await listPinnedTaskbarLaunchers();
      const nextLaunchers = preserveExplorerTaskbarPins(explorerLaunchers);
      this.#launcherOrder = reconcileTaskbarLauncherOrder(this.#launcherOrder, nextLaunchers);
      void saveStringList('launcherOrder', this.#launcherOrder).catch((error) => {
        console.warn('Launcher order could not be saved; the order stays for this session', error);
      });
      this.launchers = orderTaskbarLaunchers(nextLaunchers, this.#launcherOrder);
    } catch (error) {
      console.error('Failed to load pinned taskbar launchers', error);
      this.launchers = [];
      this.#launcherOrder = [];
    }
  }
}
