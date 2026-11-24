import type { StackFileOperationProgress } from '../../ipc/events.js';
import { pasteFailureSummary, type StackArchiveDestinationMode, type StackArchiveExtractor } from '../../lib/stackPopup';
import { applyStackFolderListing } from '../../lib/stackPopupState';
import { stackBrowserDeletePrompt } from './viewModel';
import { newOperationId, operationLabel } from './operationProgress';
import { operationErrorMessage, stackArchiveEntry } from './stackBrowserHelpers';
import type { StackBrowserApi } from './stackBrowserApi';
import type { LocalDragSession, StackPopupCore } from './popupCore.svelte';

type OperationDetails = Partial<StackFileOperationProgress>;

/**
 * Clipboard, paste, delete, undo, extract and drop-move: every operation that mutates files and
 * reports progress. One operation runs at a time (`fileTransferPending`); each continuation checks
 * that it still owns `activeOperation` before touching the view.
 */
export class FileOperationsController {
  /** Ticks once a second while an operation is active so the elapsed time redraws. */
  clock = $state(Date.now());
  pasteBusyMessage = $state('');

  private clockTimer: number | null = null;

  constructor(private readonly core: StackPopupCore, private readonly api: StackBrowserApi) {}

  dispose(): void {
    this.stopClock();
  }

  // ----- progress state -----

  begin(operation: StackFileOperationProgress['operation'], phase: StackFileOperationProgress['phase'], details: OperationDetails = {}): string {
    const operationId = newOperationId();
    const startedAt = Date.now();
    this.core.activeOperation = {
      operationId, operation, phase, determinate: false, ...details, startedAt, updatedAt: startedAt, elapsedMs: 0
    };
    this.startClock();
    this.core.errorMessage = '';
    return operationId;
  }

  private startClock(): void {
    this.clock = Date.now();
    if (this.clockTimer !== null) return;
    this.clockTimer = window.setInterval(() => { this.clock = Date.now(); }, 1000);
  }

  private stopClock(): void {
    if (this.clockTimer === null) return;
    window.clearInterval(this.clockTimer);
    this.clockTimer = null;
  }

  private markRefreshing(operationId: string): void {
    const active = this.core.activeOperation;
    if (active?.operationId !== operationId) return;
    this.core.activeOperation = { ...active, phase: 'refreshing', determinate: false };
  }

  private fail(operationId: string, message: string): void {
    const active = this.core.activeOperation;
    if (active?.operationId !== operationId) return;
    this.core.activeOperation = { ...active, phase: 'failed', error: message };
    this.stopClock();
  }

  private finish(operationId: string, message?: string): void {
    const active = this.core.activeOperation;
    if (active?.operationId !== operationId) return;
    this.core.activeOperation = { ...active, phase: message ? 'failed' : 'completed', error: message };
    this.stopClock();
  }

  /** Native progress events for the active operation. */
  handleProgress = (payload: StackFileOperationProgress): void => {
    const core = this.core;
    const active = core.activeOperation;
    if (!active || payload.operationId !== active.operationId) return;
    core.activeOperation = { ...active, ...payload };
    if (payload.phase === 'completed') this.markRefreshing(payload.operationId);
    if (payload.phase === 'failed') {
      core.errorMessage = payload.error || payload.message || `${operationLabel(payload.operation)} failed`;
      // Individual Recycle Bin operations may fail while the selected batch continues.
      if (payload.operation !== 'delete') this.stopClock();
    }
  };

  recordUndo = (receipt: string | null | undefined, kind: 'move' | 'delete' = 'move'): void => {
    if (!this.core.disposed && receipt !== undefined) this.core.undoReceipt = receipt === null ? null : { id: receipt, kind };
  };

  // ----- clipboard -----

  async copySelected(cut: boolean): Promise<void> {
    const core = this.core;
    const paths = core.selectedPaths;
    if (!paths.length || core.fileTransferPending || core.fileOperationBusy || core.disposed) return;
    core.c.menus.closeMenus();
    core.fileTransferPending = true;
    try {
      await this.api.copyItems(paths, cut);
      if (core.disposed) return;
      core.errorMessage = '';
      core.view = { ...core.view, statusMessage: `${cut ? 'Cut' : 'Copied'} ${paths.length} item${paths.length === 1 ? '' : 's'}` };
    } catch (error) {
      if (core.disposed) return;
      console.error('Failed to copy stack items', error);
      core.errorMessage = operationErrorMessage(error, cut ? 'Cut unavailable' : 'Copy unavailable');
    } finally {
      core.fileTransferPending = false;
    }
  }

  async pasteIntoCurrentFolder(): Promise<void> {
    const core = this.core;
    const folder = core.currentPath;
    if (!folder || core.disposed) return;
    if (core.fileTransferPending || core.fileOperationBusy) {
      this.pasteBusyMessage = 'File operation busy. Try Paste again when it finishes.';
      return;
    }
    this.pasteBusyMessage = '';
    core.c.menus.closeMenus();

    const sequence = core.folderLoadSequence;
    const epoch = core.popupVisibilityEpoch;
    core.fileTransferPending = true;
    const operationId = this.begin('paste', 'planning');
    const refreshGit = core.c.git.captureInvalidation();
    try {
      const listing = await this.api.pasteItems(folder, operationId, refreshGit, this.recordUndo);
      if (core.disposed || core.activeOperation?.operationId !== operationId) return;
      if (folder === core.view.currentPath && sequence === core.folderLoadSequence && epoch === core.popupVisibilityEpoch) {
        core.view = applyStackFolderListing(core.view, folder, listing);
      }
      core.errorMessage = pasteFailureSummary(listing.pasteFailures);
      this.finish(operationId, core.errorMessage || undefined);
    } catch (error) {
      if (core.disposed || core.activeOperation?.operationId !== operationId) return;
      console.error('Failed to paste stack items', error);
      core.errorMessage = operationErrorMessage(error, 'Paste unavailable');
      this.fail(operationId, core.errorMessage);
    } finally {
      core.fileTransferPending = false;
    }
  }

  /** Paths dropped from outside (HTML or native drop): copy or move into `destinationPath`. */
  async pasteDroppedPaths(paths: string[], destinationPath: string, move: boolean): Promise<void> {
    const core = this.core;
    if (!paths.length || !destinationPath || core.fileTransferPending || core.fileOperationBusy || core.disposed) return;
    const folder = core.view.currentPath;
    const sequence = core.folderLoadSequence;
    const epoch = core.popupVisibilityEpoch;
    core.fileTransferPending = true;
    const operationId = this.begin('paste', move ? 'moving' : 'copying');
    const refreshGit = core.c.git.captureInvalidation();
    try {
      await this.api.copyItems(paths, move);
      const listing = await this.api.pasteItems(destinationPath, operationId, refreshGit, this.recordUndo);
      if (core.disposed) return;
      if (destinationPath === folder && folder === core.view.currentPath && sequence === core.folderLoadSequence && epoch === core.popupVisibilityEpoch) {
        core.view = applyStackFolderListing(core.view, folder, listing);
      } else if (destinationPath !== folder) {
        await core.c.listing.refreshExternalRows(folder, sequence, epoch, true);
      }
      if (core.disposed || core.activeOperation?.operationId !== operationId) return;
      core.errorMessage = pasteFailureSummary(listing.pasteFailures);
      this.finish(operationId, core.errorMessage || undefined);
    } catch (error) {
      if (core.disposed || core.activeOperation?.operationId !== operationId) return;
      console.error('Failed to drop stack items', error);
      core.errorMessage = operationErrorMessage(error, 'Drop unavailable');
      this.fail(operationId, core.errorMessage);
      await core.c.listing.refreshExternalRows(folder, sequence, epoch, true);
    } finally {
      core.fileTransferPending = false;
    }
  }

  /** Commit a local row-to-folder drop prepared at drag start. */
  async moveLocalDrop(session: LocalDragSession, requestId: string, destination: string): Promise<void> {
    const core = this.core;
    if (!core.c.drag.canDropLocally(session)) return;
    core.fileTransferPending = true;
    const operationId = this.begin('paste', 'moving');
    const refreshGit = core.c.git.captureInvalidation();
    try {
      const result = await this.api.commitLocalDrop(requestId, destination);
      if (core.disposed) return;
      this.recordUndo(result.undoMoveId);
      if (result.moved) {
        refreshGit();
        await core.c.listing.refreshExternalRows(session.folderPath, session.loadSequence, session.visibilityEpoch, true);
      }
      if (core.disposed || core.activeOperation?.operationId !== operationId) return;
      core.errorMessage = pasteFailureSummary(result.failures);
      this.finish(operationId, core.errorMessage || undefined);
    } catch (error) {
      if (core.disposed || core.activeOperation?.operationId !== operationId) return;
      core.errorMessage = operationErrorMessage(error, 'Move unavailable');
      this.fail(operationId, core.errorMessage);
    } finally {
      core.fileTransferPending = false;
    }
  }

  // ----- undo -----

  async undoLast(): Promise<void> {
    const core = this.core;
    if (!core.canUndoMove || !core.undoReceipt || core.fileTransferPending || core.disposed || document.hidden) return;
    const receipt = core.undoReceipt;
    const folder = core.view.currentPath;
    const sequence = core.folderLoadSequence;
    const epoch = core.popupVisibilityEpoch;
    const refreshGit = core.c.git.captureInvalidation();
    core.fileTransferPending = true;
    core.undoReceipt = null;
    core.errorMessage = '';
    const operationId = this.begin('paste', 'moving', { message: receipt.kind === 'delete' ? 'Undoing delete…' : 'Undoing move…' });
    try {
      const result = await this.api.undoMove(receipt.id);
      if (core.disposed) return;
      if (result.moved) {
        refreshGit();
        await core.c.listing.refreshExternalRows(folder, sequence, epoch, true);
      }
      if (core.disposed || core.activeOperation?.operationId !== operationId) return;
      core.errorMessage = pasteFailureSummary(result.failures, 'Undo');
      this.finish(operationId, core.errorMessage || undefined);
      const settled = core.activeOperation;
      if (settled) {
        core.activeOperation = {
          ...settled,
          message: core.errorMessage ? 'Undo incomplete' : result.moved ? (receipt.kind === 'delete' ? 'Deleted items restored' : 'Move undone') : 'Nothing to undo'
        };
      }
    } catch (error) {
      if (core.disposed || core.activeOperation?.operationId !== operationId) return;
      core.errorMessage = operationErrorMessage(error, `Undo ${receipt.kind} unavailable`);
      this.fail(operationId, core.errorMessage);
      const failed = core.activeOperation;
      if (failed) core.activeOperation = { ...failed, message: 'Undo failed' };
    } finally {
      core.fileTransferPending = false;
    }
  }

  // ----- delete -----

  deleteSelected(): void {
    const core = this.core;
    if (core.fileTransferPending || core.fileOperationBusy || core.deleteConfirmation || core.disposed || !core.folderWatchVisible ||
      document.hidden || core.loadingPath || core.hasRetainedRows) return;
    core.c.menus.closeMenus();
    if (!core.selectedPaths.length || !core.currentPath) return;

    const deletePrompt = stackBrowserDeletePrompt(core.entries, core.selectedPaths, core.view.selectedPath);
    if (!deletePrompt.canDelete) return;

    core.deleteConfirmation = {
      title: deletePrompt.title,
      message: deletePrompt.message,
      paths: deletePrompt.paths,
      folderPath: core.currentPath,
      loadSequence: core.folderLoadSequence,
      visibilityEpoch: core.popupVisibilityEpoch
    };
  }

  cancelDelete = (): void => {
    this.core.deleteConfirmation = null;
    this.core.c.viewport.focusGrid();
  };

  confirmDelete = async (): Promise<void> => {
    const core = this.core;
    const pendingDelete = core.deleteConfirmation;
    if (!pendingDelete || core.fileTransferPending || core.fileOperationBusy) return;

    const { loadSequence: sequence, visibilityEpoch: epoch } = pendingDelete;
    const isCurrent = () => !core.disposed && core.folderWatchVisible && !document.hidden &&
      core.currentPath === pendingDelete.folderPath && sequence === core.folderLoadSequence && epoch === core.popupVisibilityEpoch;
    if (!isCurrent()) {
      core.deleteConfirmation = null;
      return;
    }
    const refreshGit = core.c.git.captureInvalidation();
    core.fileTransferPending = true;
    core.deleteConfirmation = null;
    const operationId = this.begin('delete', 'deleting', {
      determinate: false,
      completedItems: 0,
      totalItems: pendingDelete.paths.length
    });
    let focusHoldStarted = false;
    try {
      await this.api.beginFocusLossHold();
      focusHoldStarted = true;
      if (!await core.c.watch.popupIsVisible() || !isCurrent()) {
        this.finish(operationId);
        return;
      }
      const result = await this.api.deleteItems(pendingDelete.paths, operationId);
      if (core.disposed) return;
      this.recordUndo(result.undoMoveId, 'delete');
      if (result.deleted) {
        refreshGit();
        this.markRefreshing(operationId);
        await core.c.listing.refreshExternalRows(pendingDelete.folderPath, sequence, epoch, true);
      }
      if (core.disposed || core.activeOperation?.operationId !== operationId) return;
      if (sequence === core.folderLoadSequence && epoch === core.popupVisibilityEpoch) core.c.viewport.focusGrid();
      core.errorMessage = pasteFailureSummary(result.failures, 'Delete');
      this.finish(operationId, core.errorMessage || undefined);
    } catch (error) {
      if (core.disposed || core.activeOperation?.operationId !== operationId) return;
      console.error('Failed to delete stack item', error);
      core.errorMessage = operationErrorMessage(error, 'Delete unavailable');
      this.fail(operationId, core.errorMessage);
    } finally {
      if (focusHoldStarted) {
        try {
          await this.api.endFocusLossHold();
        } catch (error) {
          console.error('Failed to release stack popup focus hold', error);
          core.errorMessage ||= operationErrorMessage(error, 'Stack Browser focus restore failed');
        }
      }
      core.fileTransferPending = false;
    }
  };

  // ----- extract -----

  async extractSelected(destinationMode: StackArchiveDestinationMode, extractor: StackArchiveExtractor = 'builtin'): Promise<void> {
    const core = this.core;
    core.c.menus.closeMenus();
    const archive = stackArchiveEntry(core.selectedEntry);
    if (!archive) return;

    const operationId = this.begin('extract', 'extracting', { currentPath: archive.path, determinate: false });
    const refreshGit = core.c.git.captureInvalidation();
    try {
      await this.api.extractArchive(archive.path, destinationMode, extractor, operationId);
      refreshGit();
      this.markRefreshing(operationId);
      const listing = await this.api.listFolder(core.currentPath);
      core.view = applyStackFolderListing(core.view, core.currentPath, listing);
      core.errorMessage = '';
      this.finish(operationId);
    } catch (error) {
      console.error('Failed to extract stack archive', error);
      core.errorMessage = operationErrorMessage(error, 'Extract archive unavailable');
      this.fail(operationId, core.errorMessage);
    }
  }
}
