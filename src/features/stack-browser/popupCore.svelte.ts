import type { StackFileOperationProgress } from '../../ipc/events.js';
import type { StackEntry } from '../../lib/stackPopup';
import {
  canNavigateStackBack,
  canNavigateStackForward,
  defaultStackPopupViewState,
  selectedStackEntry,
  selectedStackPaths,
  stackBreadcrumbSegments,
  stackPopupHasRetainedRows,
  type StackPopupViewState
} from '../../lib/stackPopupState';
import type { StackRowDragIntent } from './nativeDragIntent';
import type { PendingBasicTextEditorExit } from './basicTextEditorExit';
import { isOperationBusy } from './operationProgress';
import type { StackContextMenuPlacement } from './contextMenuLayout';
import { stackBrowserBreadcrumbOverflow, stackBrowserSearchEntries } from './viewModel';
import type { StackPopupControllers } from './popupHub.svelte';

export type LocalDragSession = {
  paths: string[];
  folderPath: string;
  loadSequence: number;
  visibilityEpoch: number;
  grid: HTMLDivElement;
  prepared: Promise<{ requestId: string } | { error: unknown }>;
};

export type DeleteConfirmation = {
  title: string;
  message: string;
  paths: string[];
  folderPath: string;
  loadSequence: number;
  visibilityEpoch: number;
};

export type UndoReceipt = { id: string; kind: 'move' | 'delete' };
export type RowMenuState = StackContextMenuPlacement & { path: string };

/** DOM nodes the controllers act on. Bound by the views; deliberately not reactive. */
export type StackPopupDom = {
  surface: HTMLElement | null;
  detailsGrid: HTMLDivElement | null;
  detailsBody: HTMLDivElement | null;
  editorInput: HTMLInputElement | null;
  pathInput: HTMLInputElement | null;
  searchInput: HTMLInputElement | null;
  resizeGrip: HTMLButtonElement | null;
};

/**
 * State shared by the Stack Browser controllers: the folder view, the modal/overlay flags that gate
 * drag and undo, and the lifecycle counters every async flow checks before committing a result.
 * Each controller owns its private state; only cross-cutting flags live here.
 */
export class StackPopupCore {
  /** Controllers are attached by `createStackPopup` right after construction. */
  c!: StackPopupControllers;

  readonly dom: StackPopupDom = {
    surface: null, detailsGrid: null, detailsBody: null, editorInput: null, pathInput: null, searchInput: null, resizeGrip: null
  };

  view = $state.raw<StackPopupViewState>(defaultStackPopupViewState);
  loadingPath = $state<string | null>(null);
  errorMessage = $state('');
  searchQuery = $state('');

  folderWatchVisible = $state(true);
  editorPath = $state<string | null>(null);
  gitStatusPopupOpen = $state(false);
  rowMenu = $state.raw<RowMenuState | null>(null);
  backgroundMenu = $state.raw<StackContextMenuPlacement | null>(null);
  deleteConfirmation = $state.raw<DeleteConfirmation | null>(null);
  pendingEditorExit = $state.raw<PendingBasicTextEditorExit | null>(null);
  createFolderDraft = $state<string | null>(null);
  renameDraft = $state<string | null>(null);
  rowDragIntent = $state.raw<StackRowDragIntent>(null);
  pendingLocalDrop = $state.raw<LocalDragSession | null>(null);
  outboundDragging = $state(false);
  fileTransferPending = $state(false);
  activeOperation = $state.raw<StackFileOperationProgress | null>(null);
  undoReceipt = $state.raw<UndoReceipt | null>(null);

  // Lifecycle guards (read inside async continuations; never rendered).
  disposed = false;
  folderWatchEnabled = true;
  folderLoadSequence = 0;
  popupVisibilityEpoch = 0;
  editorDirty = false;

  currentPath = $derived(this.view.currentPath);
  entries = $derived(this.view.entries);
  visibleEntries = $derived(stackBrowserSearchEntries(this.entries, this.searchQuery));
  selectedEntry = $derived<StackEntry | null>(selectedStackEntry(this.view) ?? null);
  selectedPaths = $derived(selectedStackPaths(this.view));
  selectedPathSet = $derived(new Set(this.view.selectedPaths));
  hasSelection = $derived(this.selectedPaths.length > 0);
  canGoBack = $derived(canNavigateStackBack(this.view));
  canGoForward = $derived(canNavigateStackForward(this.view));
  breadcrumbs = $derived(stackBreadcrumbSegments(this.currentPath));
  breadcrumbOverflow = $derived(stackBrowserBreadcrumbOverflow(this.breadcrumbs, 5));
  hasRetainedRows = $derived(stackPopupHasRetainedRows(this.view));
  fileOperationBusy = $derived(isOperationBusy(this.activeOperation));
  undoLabel = $derived(this.undoReceipt?.kind === 'delete' ? 'Undo delete' : 'Undo move');

  /** Any overlay, draft or pending gesture that makes a row drag illegitimate. */
  dragBlocked = $derived(
    !!this.loadingPath || !this.folderWatchVisible || !!this.editorPath || this.gitStatusPopupOpen ||
    !!this.rowMenu || !!this.backgroundMenu || !!this.deleteConfirmation || !!this.pendingEditorExit ||
    this.createFolderDraft !== null || this.renameDraft !== null
  );

  canUndoMove = $derived(
    !!this.undoReceipt && !this.fileTransferPending && !this.fileOperationBusy && this.folderWatchVisible &&
    !!this.currentPath && !this.editorPath && !this.gitStatusPopupOpen &&
    !this.rowMenu && !this.backgroundMenu && !this.deleteConfirmation && !this.pendingEditorExit &&
    this.createFolderDraft === null && this.renameDraft === null && !this.rowDragIntent &&
    !this.pendingLocalDrop && !this.outboundDragging
  );

  setError(message: string): void {
    this.errorMessage = message;
  }
}
