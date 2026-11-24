import { tick } from 'svelte';
import type { StackGitStatus } from '../../lib/stackPopup';
import { buildStackGitStatusIndex } from '../../lib/stackRowDisplay';
import { operationErrorMessage } from './stackBrowserHelpers';
import type { StackGitStatusFilter } from './gitBadges';
import type { StackBrowserApi } from './stackBrowserApi';
import type { StackPopupCore } from './popupCore.svelte';

export type StackGitContext = NonNullable<Awaited<ReturnType<StackBrowserApi['getGitContext']>>>;
type RepositoryIdentity = Pick<StackGitContext, 'repositoryRoot' | 'gitDir'>;

export function sameGitRepository(left: RepositoryIdentity | null, right: RepositoryIdentity | null): boolean {
  return left !== null && right !== null && left.repositoryRoot === right.repositoryRoot && left.gitDir === right.gitDir;
}

/**
 * Git summary and context for the folder on screen. A repository generation and a refresh revision
 * fence every read: a summary only lands while it still belongs to the repository and revision that
 * requested it. The folder watcher drives refreshes through `invalidateSummary`.
 */
export class StackGitController {
  private readonly core: StackPopupCore;
  private readonly api: StackBrowserApi;

  status = $state.raw<StackGitStatus | null>(null);
  statusPath = $state('');
  repositoryContext = $state.raw<StackGitContext | null>(null);
  verifiedFolder = $state('');
  errorMessage = $state('');
  popupFilter = $state<StackGitStatusFilter>('all');
  panelRefresh = $state.raw<() => void>(() => {});
  editorSaved = $state.raw<() => void>(() => {});

  statusIndex = $derived.by(() =>
    buildStackGitStatusIndex(this.status, this.statusPath, this.core.currentPath, this.repositoryContext?.canonicalPath)
  );

  private generation = 0;
  private refreshRevision = 0;
  private contextSequence = 0;
  private pending: { generation: number; revision: number; promise: Promise<void> } | null = null;
  private summaryRequested = false;

  constructor(core: StackPopupCore, api: StackBrowserApi) {
    this.core = core;
    this.api = api;
  }

  get summaryWasRequested(): boolean {
    return this.summaryRequested;
  }

  // ----- lifecycle -----

  dispose(): void {
    this.generation += 1;
    this.contextSequence += 1;
  }

  /** The popup was hidden: the next visible summary must be fetched again. */
  onHidden(wasVisible: boolean): void {
    if (wasVisible) {
      this.refreshRevision += 1;
      this.summaryRequested = false;
    }
  }

  // ----- context -----

  retireRepository(context: StackGitContext | null): void {
    this.generation += 1;
    this.refreshRevision = 0;
    this.repositoryContext = context;
    this.pending = null;
    this.summaryRequested = false;
    this.status = null;
    this.verifiedFolder = '';
    this.statusPath = '';
    this.errorMessage = '';
    this.core.gitStatusPopupOpen = false;
  }

  /** Drop the verified-folder claim when the listing is about to commit another folder. */
  prepareForFolderCommit(folderPath: string): void {
    if (folderPath === this.core.currentPath) return;
    this.core.gitStatusPopupOpen = false;
    this.verifiedFolder = '';
    this.statusPath = '';
  }

  async resolveFolderContext(folderPath: string): Promise<void> {
    const sequence = ++this.contextSequence;
    if (folderPath !== this.verifiedFolder) {
      this.verifiedFolder = '';
      this.statusPath = '';
    }
    try {
      const context = await this.api.getGitContext(folderPath);
      if (this.core.disposed || !this.core.folderWatchVisible || sequence !== this.contextSequence) return;
      if (!sameGitRepository(this.repositoryContext, context)) this.retireRepository(context);
      if (context) {
        this.repositoryContext = context;
        this.verifiedFolder = folderPath;
        this.statusPath = folderPath;
      }
      const watchReady = this.core.c.watch.reconcile(folderPath, context);
      if (context && !this.summaryRequested) void this.requestSummary();
      await watchReady;
    } catch (error) {
      if (this.core.disposed || !this.core.folderWatchVisible || sequence !== this.contextSequence) return;
      this.retireRepository(null);
      this.errorMessage = `Git context unavailable: ${operationErrorMessage(error, 'Try Refresh')}. Retry with Refresh.`;
      await this.core.c.watch.reconcile(folderPath, null);
    }
  }

  /**
   * Re-read the context for a watcher flight. Returns false when the flight was superseded
   * (navigation, hide, newer context read, or a different watch epoch).
   */
  async revalidateExternalContext(path: string, loadSequence: number, epoch: number): Promise<boolean> {
    const core = this.core;
    const watch = core.c.watch;
    const sequence = ++this.contextSequence;
    const superseded = async () => !await watch.popupIsVisible() || core.disposed || sequence !== this.contextSequence ||
      epoch !== watch.epoch || path !== core.currentPath || loadSequence !== core.folderLoadSequence;
    try {
      const context = await this.api.getGitContext(path);
      if (await superseded()) return false;
      if (!sameGitRepository(this.repositoryContext, context) && (this.repositoryContext || context)) this.retireRepository(context);
      this.repositoryContext = context;
      this.verifiedFolder = context ? path : '';
      this.statusPath = this.verifiedFolder;
      // This flight reads rows/status after registration itself, so a replaced
      // watch does not enqueue a redundant registration-gap catchup.
      await watch.reconcile(path, context, false);
      return sequence === this.contextSequence;
    } catch (error) {
      if (await superseded()) return false;
      this.retireRepository(null);
      this.errorMessage = `Git context unavailable: ${operationErrorMessage(error, 'Try Refresh')}. Retry with Refresh.`;
      // Git discovery is optional. Native registration independently verifies
      // the current folder and can still deliver plain filesystem changes.
      await watch.reconcile(path, null, false);
      return sequence === this.contextSequence;
    }
  }

  // ----- summary -----

  private owns(generation: number, revision: number): boolean {
    return !this.core.disposed && generation === this.generation && revision === this.refreshRevision;
  }

  async joinPendingSummary(): Promise<void> {
    while (this.pending) await this.pending.promise;
  }

  requestSummary(): Promise<void> {
    const context = this.repositoryContext;
    if (!context || !this.core.folderWatchVisible || this.core.disposed) return Promise.resolve();
    const generation = this.generation;
    const revision = this.refreshRevision;
    if (this.pending?.generation === generation && this.pending.revision === revision) return this.pending.promise;
    this.errorMessage = '';
    this.summaryRequested = true;
    const promise = (async () => {
      try {
        const status = await this.api.getGitSummary(context.repositoryRoot);
        if (!this.owns(generation, revision)) return;
        if (status && status.repositoryRoot !== context.repositoryRoot) throw new Error('Repository changed.');
        // A refresh retains the known remote link until this revision's metadata arrives.
        this.status = status ? { ...status, remoteRepositoryUrl: this.status?.remoteRepositoryUrl ?? status.remoteRepositoryUrl } : null;
        this.statusPath = this.verifiedFolder;
        await tick();
        if (status && this.owns(generation, revision)) void this.enrichSummary(context, generation, revision);
      } catch (error) {
        if (this.owns(generation, revision)) {
          this.errorMessage = `Git refresh failed: ${operationErrorMessage(error, 'Status unavailable')}. Retry with Refresh.`;
        }
      } finally {
        if (this.pending?.generation === generation && this.pending.revision === revision) this.pending = null;
      }
    })();
    this.pending = { generation, revision, promise };
    return promise;
  }

  private async enrichSummary(context: StackGitContext, generation: number, revision: number): Promise<void> {
    try {
      const metadata = await this.api.getGitMetadata(context.repositoryRoot);
      if (!this.owns(generation, revision) || !metadata || !sameGitRepository(context, metadata) || !this.status) return;
      this.status = { ...this.status, remoteRepositoryUrl: metadata.remoteRepositoryUrl, ahead: metadata.ahead, behind: metadata.behind };
    } catch (error) {
      if (this.owns(generation, revision)) {
        this.errorMessage = `Git metadata unavailable: ${operationErrorMessage(error, 'Try Refresh')}. Retry with Refresh.`;
      }
    }
  }

  invalidateSummary(generation = this.generation): void {
    if (generation !== this.generation || !this.repositoryContext) return;
    this.refreshRevision += 1;
    this.summaryRequested = false;
    if (this.core.folderWatchVisible && this.verifiedFolder === this.core.currentPath) void this.requestSummary();
  }

  /** Snapshot ownership now; the returned function invalidates the summary if this operation still owns it. */
  captureInvalidation(): () => void {
    const generation = this.generation;
    const contextSequence = this.contextSequence;
    const folderPath = this.core.currentPath;
    return () => {
      // The first context can finish while a save/mutation is pending. Its new
      // generation still owns this operation if no navigation superseded it.
      if (generation === this.generation || (contextSequence === this.contextSequence && folderPath === this.verifiedFolder)) {
        this.invalidateSummary();
      }
    };
  }

  // ----- panel -----

  openStatusPopup(filter: StackGitStatusFilter = 'all'): void {
    const core = this.core;
    core.c.menus.closeMenus();
    core.c.viewport.captureCheckpoint();
    this.popupFilter = filter;
    this.panelRefresh = this.captureInvalidation();
    core.gitStatusPopupOpen = true;
    core.c.panes.loadGitPane();
  }

  /** Passed by value to the Git panel, so it must stay bound. */
  closeStatusPopup = (): void => {
    this.core.gitStatusPopupOpen = false;
  };

  async openRemoteRepository(url: string | null | undefined): Promise<void> {
    if (!url) return;
    try {
      await this.api.openGitRemoteUrl(url);
      this.core.errorMessage = '';
    } catch (error) {
      console.error('Failed to open git remote repository', error);
      this.core.errorMessage = operationErrorMessage(error, 'Git remote unavailable');
    }
  }
}
