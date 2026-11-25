import { EVENTS } from '../../ipc/events.js';
import {
  STACK_FOLDER_CHANGED_EVENT,
  STACK_FOLDER_WATCH_ERROR_EVENT,
  type StackFolderWatchChange,
  type StackFolderWatchError
} from '../../lib/stackPopup';
import { trackListener } from '../../ipc/subscriptions';
import { operationErrorMessage } from './stackBrowserHelpers';
import type { StackGitContext } from './gitController.svelte';
import type { StackBrowserApi } from './stackBrowserApi';
import type { StackPopupCore } from './popupCore.svelte';

type Unlisten = () => void;

/**
 * Native folder watch for the folder (or Git repository) on screen. Registration is serialized
 * through one chain; every registration carries an epoch so a replaced, hidden or failed watch can
 * never deliver into a newer subscription. Changes are coalesced and drained by one flight at a time.
 */
export class FolderWatchController {
  errorMessage = $state('');
  /** Bumped on every (re)registration and suspension; async work compares it to know it is stale. */
  epoch = 0;

  private desired: { key: string; path: string; epoch: number } | null = null;
  private active: { key: string; watchId: string; epoch: number } | null = null;
  private chain: Promise<void> = Promise.resolve();
  private timer: number | null = null;
  private externalRefreshDirty = false;
  private externalGitDirty = false;
  private externalRefreshPending = false;
  private deliveryReady = false;
  private startingEpoch: number | null = null;
  private pendingErrors: StackFolderWatchError[] = [];

  constructor(private readonly core: StackPopupCore, private readonly api: StackBrowserApi) {}

  get hasActiveWatch(): boolean {
    return this.active !== null;
  }

  /** Refresh clears a dead desired watch so reconciliation registers again. */
  resetDesiredWhenInactive(): void {
    if (!this.active) this.desired = null;
  }

  async startDelivery(unlisteners: Unlisten[], isDisposed: () => boolean): Promise<void> {
    const popup = this.api.currentWindow();
    const registrations: Promise<Unlisten>[] = [
      this.api.listen<StackFolderWatchChange>(STACK_FOLDER_CHANGED_EVENT, ({ payload }) => {
        if (payload.watchId === this.active?.watchId) this.queueExternalRefresh(true);
      }),
      this.api.listen<StackFolderWatchError>(STACK_FOLDER_WATCH_ERROR_EVENT, ({ payload }) => {
        if (payload.watchId === this.active?.watchId) this.fail(payload);
        else if (this.startingEpoch !== null && this.startingEpoch === this.desired?.epoch) {
          // A native worker can fail after registration but before its ACK
          // reaches this renderer. Admit only the ACK's exact token below.
          this.pendingErrors = [...this.pendingErrors, payload].slice(-4);
        }
      }),
      this.api.listen(EVENTS.stackPopupClosed, () => this.suspend()),
      trackListener(popup.listen('tauri://destroyed', () => this.suspend()))
    ];
    // Focus is only a visibility observation, never an eligibility requirement.
    if (typeof popup.onFocusChanged === 'function') {
      registrations.push(trackListener(popup.onFocusChanged((event: { payload: boolean }) => {
        void this.observeVisibility();
        // Recovery for an open event missed while hidden/unfocused; losing focus never pulls.
        if (event?.payload === true) void this.core.c.routing.reconcileLatestRequest();
      })));
    }
    const listeners = await Promise.allSettled(registrations);
    this.deliveryReady = listeners.every((registration) => registration.status === 'fulfilled');
    for (const registration of listeners) {
      if (registration.status === 'rejected') {
        if (!isDisposed()) this.errorMessage = 'Automatic folder updates unavailable. Use Refresh.';
        continue;
      }
      if (isDisposed()) registration.value();
      else unlisteners.push(registration.value);
    }
    if (isDisposed()) return;
    const visibilityChanged = () => {
      void this.observeVisibility();
      if (!document.hidden) void this.core.c.routing.reconcileLatestRequest();
    };
    document.addEventListener('visibilitychange', visibilityChanged);
    unlisteners.push(() => document.removeEventListener('visibilitychange', visibilityChanged));
  }

  async popupIsVisible(): Promise<boolean> {
    if (this.core.disposed || !this.core.folderWatchVisible) return false;
    try {
      const visible = await this.api.currentWindow().isVisible();
      return visible && this.core.folderWatchVisible && !this.core.disposed;
    } catch {
      return false;
    }
  }

  fail(error: StackFolderWatchError): void {
    this.errorMessage = `Automatic folder updates stopped: ${error.message}. Use Refresh to retry.`;
    this.suspend(false);
  }

  async observeVisibility(): Promise<void> {
    if (this.core.disposed) return;
    try {
      if (!await this.api.currentWindow().isVisible()) this.suspend();
    } catch {
      // Failure to establish visibility never admits background work.
      this.suspend();
    }
  }

  suspend(hiding = true): void {
    const core = this.core;
    core.c.drag.cancel();
    if (hiding) {
      core.deleteConfirmation = null;
      core.c.git.onHidden(core.folderWatchVisible);
      core.folderWatchVisible = false;
      core.popupVisibilityEpoch += 1;
    } else {
      core.folderWatchEnabled = false;
    }
    this.epoch += 1;
    const epoch = this.epoch;
    this.desired = null;
    this.externalRefreshDirty = false;
    this.externalGitDirty = false;
    if (this.timer !== null) window.clearTimeout(this.timer);
    this.timer = null;
    const retired = this.active;
    this.active = null;
    this.chain = this.chain.then(async () => {
      if (retired) await this.api.stopFolderWatch(retired.watchId);
    }).catch((error) => {
      if (!core.disposed && epoch === this.epoch) {
        this.errorMessage = `Automatic folder updates unavailable: ${operationErrorMessage(error, 'Watch cleanup failed')}. Use Refresh.`;
      }
    });
  }

  reconcile(folderPath: string, context: StackGitContext | null, catchup = true): Promise<void> {
    const core = this.core;
    if (!core.folderWatchVisible || !core.folderWatchEnabled || core.disposed || !this.deliveryReady) return Promise.resolve();
    const key = context ? `${context.repositoryRoot}\0${context.gitDir}` : `folder:${folderPath}`;
    if (this.desired?.key === key) return this.chain;
    const desired = { key, path: context?.repositoryRoot ?? folderPath, epoch: ++this.epoch };
    this.desired = desired;
    const retired = this.active;
    this.active = null;
    this.chain = this.chain.then(async () => {
      if (retired) await this.api.stopFolderWatch(retired.watchId);
      if (!await this.popupIsVisible() || this.desired !== desired) return;
      this.startingEpoch = desired.epoch;
      this.pendingErrors = [];
      let watch: Awaited<ReturnType<StackBrowserApi['startFolderWatch']>>;
      let earlyError: StackFolderWatchError | undefined;
      try {
        watch = await this.api.startFolderWatch(desired.path);
        earlyError = this.pendingErrors.find((error) => error.watchId === watch.watchId);
      } finally {
        this.startingEpoch = null;
        this.pendingErrors = [];
      }
      if (!await this.popupIsVisible() || core.disposed || this.desired !== desired) {
        await this.api.stopFolderWatch(watch.watchId);
        return;
      }
      this.active = { key, watchId: watch.watchId, epoch: desired.epoch };
      if (earlyError) {
        this.fail(earlyError);
        return;
      }
      this.errorMessage = '';
      // Registration can follow foreground reads. Catch up current rows and
      // any existing summary to close that event-delivery gap.
      if (catchup) this.queueExternalRefresh(core.c.git.summaryWasRequested);
    }).catch(async (error) => {
      if (!core.disposed && this.desired === desired) {
        await core.c.git.joinPendingSummary();
        if (core.disposed || this.desired !== desired) return;
        this.errorMessage = `Automatic folder updates unavailable: ${operationErrorMessage(error, 'Watch start failed')}. Use Refresh to retry.`;
      }
    });
    return this.chain;
  }

  queueExternalRefresh(refreshGit: boolean): void {
    if (!this.core.folderWatchVisible || !this.active || this.core.disposed) return;
    this.externalRefreshDirty = true;
    this.externalGitDirty ||= refreshGit;
    if (this.externalRefreshPending) return;
    if (this.timer !== null) window.clearTimeout(this.timer);
    this.timer = window.setTimeout(() => {
      this.timer = null;
      void this.drainExternalRefresh();
    }, 200);
  }

  private async drainExternalRefresh(): Promise<void> {
    if (this.externalRefreshPending) return;
    this.externalRefreshPending = true;
    const core = this.core;
    const git = core.c.git;
    try {
      while (this.externalRefreshDirty && this.active && await this.popupIsVisible()) {
        if (!this.active) break;
        const watch = this.active;
        const epoch = this.epoch;
        const path = core.view.currentPath;
        const loadSequence = core.folderLoadSequence;
        const refreshGit = this.externalGitDirty;
        this.externalRefreshDirty = false;
        this.externalGitDirty = false;
        try {
          await core.c.listing.pendingRead?.promise;
        } catch {
          // Catchup still retries rows after a failed foreground read.
        }
        await git.joinPendingSummary();
        if (!await this.popupIsVisible() || core.disposed || epoch !== this.epoch || watch !== this.active) continue;
        if (path !== core.view.currentPath || loadSequence !== core.folderLoadSequence) {
          this.externalRefreshDirty = true;
          this.externalGitDirty ||= refreshGit;
          continue;
        }
        const contextReady = await git.revalidateExternalContext(path, loadSequence, epoch);
        if (!contextReady || !await this.popupIsVisible() || core.disposed || path !== core.view.currentPath || loadSequence !== core.folderLoadSequence) {
          // Navigation can supersede the context read after this flight has
          // consumed its dirty flags. Keep that work only under the exact same
          // subscription; the next flight must read the newly current folder.
          if (!core.disposed && core.folderWatchVisible && watch === this.active && epoch === this.epoch
            && (path !== core.view.currentPath || loadSequence !== core.folderLoadSequence)) {
            this.externalRefreshDirty = true;
            this.externalGitDirty ||= refreshGit;
          }
          continue;
        }
        const currentEpoch = this.epoch;
        const rows = core.c.listing.refreshExternalRows(path, loadSequence, currentEpoch);
        if (refreshGit && contextReady) git.invalidateSummary();
        await Promise.all([rows, git.joinPendingSummary()]);
      }
    } finally {
      this.externalRefreshPending = false;
    }
  }
}
