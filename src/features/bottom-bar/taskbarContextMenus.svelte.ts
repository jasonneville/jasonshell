import { showContextMenuOverlay, type ContextMenuOverlaySelection } from '../../lib/contextMenuOverlay';
import { normalizeTaskGalleryProcessId } from '../../lib/taskGallery';
import { taskWindowGroupKey, type TaskWindowGroup } from '../../lib/taskbarGroups';
import { runTaskWindowAction } from '../../lib/taskbarMenus';
import type { TaskbarWindow } from '../../lib/taskbarWindows';

type CapturedWindow = Pick<TaskbarWindow, 'hwnd' | 'processId' | 'isActive'>;

type TaskGroupMenuContext = {
  token: string;
  groupKey: string;
  windows: CapturedWindow[];
};

export type ContextMenusDeps = {
  openWindows(): TaskbarWindow[];
  hidePreview(): Promise<void>;
  closeGallery(): Promise<void>;
  cancelGalleryTimers(): void;
  setMessage(message: string): void;
};

/** Task tile and capsule context menus: one live token at a time, selections validated against it. */
export class TaskContextMenusController {
  #taskMenu: { taskWindow: TaskbarWindow; token: string } | null = null;
  #groupMenu: TaskGroupMenuContext | null = null;
  #latestToken: string | null = null;
  readonly #deps: ContextMenusDeps;

  constructor(deps: ContextMenusDeps) {
    this.#deps = deps;
  }

  get latestToken() {
    return this.#latestToken;
  }

  #reserveToken() {
    const token = crypto.randomUUID();
    this.#latestToken = token;
    this.#taskMenu = null;
    this.#groupMenu = null;
    return token;
  }

  #currentCapturedWindow(context: TaskGroupMenuContext, captured: CapturedWindow) {
    return this.#deps.openWindows().find((item) => item.hwnd === captured.hwnd
      && item.processId === captured.processId
      && taskWindowGroupKey(item) === context.groupKey);
  }

  #representative(context: TaskGroupMenuContext, requireProcessId = false) {
    const survivors = context.windows.filter((item) => this.#currentCapturedWindow(context, item)
      && (!requireProcessId || normalizeTaskGalleryProcessId(item.processId)));
    return survivors.find((item) => item.isActive) ?? survivors[0];
  }

  async openTaskMenu(taskWindow: TaskbarWindow, event: MouseEvent) {
    event.preventDefault();
    event.stopPropagation();
    const token = this.#reserveToken();
    this.#taskMenu = { taskWindow, token };
    await this.#deps.hidePreview();
    if (this.#latestToken !== token) return;
    void showContextMenuOverlay({
      source: 'bottom-bar',
      kind: 'task-window',
      token,
      x: event.clientX,
      y: event.clientY,
      isMinimized: taskWindow.isMinimized,
      processId: normalizeTaskGalleryProcessId(taskWindow.processId)
    }, () => this.#latestToken === token).catch((error) => {
      if (this.#taskMenu?.token === token) this.#taskMenu = null;
      console.error('Failed to show task context menu overlay', error);
    });
  }

  async openGroupMenu(group: TaskWindowGroup, event: MouseEvent) {
    event.preventDefault();
    event.stopPropagation();
    const token = this.#reserveToken();
    const context: TaskGroupMenuContext = {
      token,
      groupKey: group.key,
      windows: Array.from(new Map(group.windows.map((item) => [item.hwnd, {
        hwnd: item.hwnd, processId: item.processId, isActive: item.isActive
      }])).values())
    };
    this.#groupMenu = context;
    this.#deps.cancelGalleryTimers();
    await Promise.all([this.#deps.closeGallery(), this.#deps.hidePreview()]);
    if (this.#latestToken !== token) return;
    const representative = this.#representative(context, true);
    void showContextMenuOverlay({
      source: 'bottom-bar', kind: 'task-group', token,
      x: event.clientX, y: event.clientY,
      processId: normalizeTaskGalleryProcessId(representative?.processId)
    }, () => this.#latestToken === token).catch((error) => {
      if (this.#groupMenu?.token === token) this.#groupMenu = null;
      console.error('Failed to show task group context menu overlay', error);
    });
  }

  async #closeAll(context: TaskGroupMenuContext) {
    let requested = 0;
    let failed = 0;
    let skipped = 0;
    for (const captured of context.windows) {
      const processId = normalizeTaskGalleryProcessId(captured.processId);
      if (!processId || !this.#currentCapturedWindow(context, captured)) {
        skipped += 1;
        continue;
      }
      try {
        await runTaskWindowAction(captured.hwnd, 'request-close', processId);
        requested += 1;
      } catch (error) {
        failed += 1;
        console.error(`Failed to request close for task window ${captured.hwnd}`, error);
      }
    }
    this.#deps.setMessage(`Close requests: ${requested}; failed: ${failed}; skipped: ${skipped}. Windows may remain open for app prompts.`);
  }

  async handleSelection(selection: ContextMenuOverlaySelection) {
    if (selection.source !== 'bottom-bar' || selection.token !== this.#latestToken) return;
    if (selection.kind === 'task-group' && selection.token === this.#groupMenu?.token) {
      if (selection.action !== 'process' && selection.action !== 'pin' && selection.action !== 'closeAll') return;
      const context = this.#groupMenu;
      this.#groupMenu = null;
      if (selection.action === 'closeAll') {
        await this.#closeAll(context);
        return;
      }
      const representative = this.#representative(context, selection.action === 'process');
      if (representative) {
        await runTaskWindowAction(representative.hwnd, selection.action,
          selection.action === 'process' ? normalizeTaskGalleryProcessId(representative.processId) : null);
      }
      return;
    }
    if (selection.kind === 'task-window' && selection.token === this.#taskMenu?.token) {
      const { taskWindow } = this.#taskMenu;
      this.#taskMenu = null;
      const processId = normalizeTaskGalleryProcessId(taskWindow.processId);
      if (selection.action === 'process') {
        if (processId) await runTaskWindowAction(taskWindow.hwnd, 'process', processId);
        return;
      }
      if (selection.action === 'focus' || selection.action === 'minimize' || selection.action === 'pin' || selection.action === 'close') {
        await runTaskWindowAction(taskWindow.hwnd, selection.action);
      }
    }
  }
}
