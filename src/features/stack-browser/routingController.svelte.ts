import { createLatest } from '../../lib/latest';
import { STACK_POPUP_OPEN_EVENT, type StackEntry } from '../../lib/stackPopup';
import {
  navigateStackHistory,
  openStackFolder,
  parentStackPath,
  stackPopupOpenPath,
  stackPopupRequestKey,
  type StackPopupOpenPayload
} from '../../lib/stackPopupState';
import { isStackBasicTextFile, operationErrorMessage } from './stackBrowserHelpers';
import { isStackBrowsableArchiveEntry } from './viewModel';
import type { StackBrowserApi } from './stackBrowserApi';
import type { StackPopupCore } from './popupCore.svelte';

/**
 * Where the popup is pointed: open requests from the shell (event plus recovery pulls), history,
 * parent navigation and opening entries. Every path into a different folder runs the editor exit
 * gate first, so a dirty draft is never discarded silently.
 */
export class RoutingController {
  private lastHandledRequestKey: string | null = null;
  private pendingRequestKey: string | null = null;
  /** Each pull takes a generation; an open event or newer pull retires it, so a stale pull never navigates. */
  private readonly pulls = createLatest();

  constructor(private readonly core: StackPopupCore, private readonly api: StackBrowserApi) {}

  // ----- open requests -----

  /**
   * Registers the open listener. It is one registration of the surface's synchronous `subscribeAll`
   * batch, so the lazy window's readiness handshake waits for it (Rust sends the open event right
   * after `surface_ready`). Requests are handled only once `after` (the folder watch delivery)
   * has started; the latest request is also pulled then, which covers an event sent before this
   * listener existed. The returned disposer is the listener's.
   */
  async listenForOpenRequests(after: Promise<void>): Promise<() => void> {
    const watchStarted = after.catch(() => undefined);
    try {
      const unlisten = await this.api.listen<StackPopupOpenPayload>(STACK_POPUP_OPEN_EVENT, (event) => {
        // A newer event always supersedes any pull still in flight.
        this.pulls.retire();
        void watchStarted.then(() => this.handleOpenRequest(event.payload));
      });
      void watchStarted.then(() => this.pullRequest('Failed to load latest stack popup request'));
      return unlisten;
    } catch (error) {
      if (!this.core.disposed) console.error('Failed to initialize stack popup open listener', error);
      void watchStarted.then(() => this.pullRequest('Failed to load latest stack popup request'));
      throw error;
    }
  }

  reconcileLatestRequest(): Promise<void> {
    return this.pullRequest('Failed to reconcile latest stack popup request');
  }

  private async pullRequest(failure: string): Promise<void> {
    if (this.core.disposed) return;
    const token = this.pulls.begin();
    try {
      const payload = await this.api.getPopupRequest();
      if (this.core.disposed || !this.pulls.isCurrent(token)) return;
      await this.handleOpenRequest(payload);
    } catch (error) {
      console.error(failure, error);
    }
  }

  async handleOpenRequest(payload: StackPopupOpenPayload): Promise<void> {
    const core = this.core;
    if (core.disposed) return;
    const path = stackPopupOpenPath(payload);
    const requestKey = stackPopupRequestKey(payload);
    if (!path || !requestKey || requestKey === this.lastHandledRequestKey || requestKey === this.pendingRequestKey) return;

    const popup = this.api.currentWindow();
    const watch = core.c.watch;
    const visibilityEpoch = watch.epoch;
    if (typeof popup.isVisible === 'function' && !await popup.isVisible()) return;
    if (visibilityEpoch !== watch.epoch && !core.folderWatchVisible) return;
    if (requestKey === this.lastHandledRequestKey || requestKey === this.pendingRequestKey) return;
    core.folderWatchVisible = true;
    core.folderWatchEnabled = true;
    this.pendingRequestKey = requestKey;
    try {
      this.lastHandledRequestKey = requestKey;
      await core.c.exit.request(
        async () => {
          if (core.disposed) return;
          await this.performOpenFolder(path);
        },
        // The discard prompt was cancelled: this request never ran, so a later delivery of it must be handled again.
        () => {
          if (this.lastHandledRequestKey === requestKey) this.lastHandledRequestKey = null;
        }
      );
    } finally {
      if (this.pendingRequestKey === requestKey) this.pendingRequestKey = null;
    }
  }

  // ----- navigation -----

  async openFolder(folderPath: string): Promise<void> {
    if (this.core.disposed) return;
    await this.core.c.exit.request(() => this.performOpenFolder(folderPath));
  }

  private async performOpenFolder(folderPath: string): Promise<void> {
    const core = this.core;
    if (core.disposed) return;
    core.c.menus.closeMenus();
    core.c.git.prepareForFolderCommit(folderPath);
    core.view = openStackFolder(core.view, folderPath);
    await core.c.listing.loadFolder(core.view.currentPath);
  }

  navigateHistory = async (direction: -1 | 1): Promise<void> => {
    const core = this.core;
    if (core.editorPath) {
      await core.c.exit.request(() => this.navigateHistory(direction));
      return;
    }
    const nextState = navigateStackHistory(core.view, direction);
    core.c.git.prepareForFolderCommit(nextState.currentPath);
    core.view = nextState;
    await core.c.listing.loadFolder(core.view.currentPath);
  };

  async navigateParent(): Promise<void> {
    const currentPath = this.core.currentPath;
    const parent = parentStackPath(currentPath);
    if (parent && parent !== currentPath) await this.openFolder(parent);
  }

  /** Enter / double-click: folders and browsable archives navigate, text files open the editor, the rest launch. */
  async activateEntry(entry: StackEntry): Promise<void> {
    const core = this.core;
    core.c.menus.closeMenus();
    if (entry.entryType === 'Folder' || isStackBrowsableArchiveEntry(entry)) {
      await this.openFolder(entry.path);
    } else if (entry.entryType === 'File' && isStackBasicTextFile(entry.path)) {
      core.c.viewport.captureCheckpoint();
      core.c.git.editorSaved = core.c.git.captureInvalidation();
      core.editorPath = entry.path;
      core.c.panes.loadEditorPane();
    } else {
      try {
        await this.api.openItem(entry.path);
      } catch (error) {
        console.error('Failed to open stack item', error);
        core.errorMessage = operationErrorMessage(error, `Open unavailable: ${entry.name}`);
      }
    }
  }
}
