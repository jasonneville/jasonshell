import type { DragDropEvent } from '@tauri-apps/api/webview';
import { folderPathsFromTransfer, normalizeDroppedPath } from '../../lib/folderDrag';
import type { StackEntry } from '../../lib/stackPopup';
import { selectStackEntry, selectedStackPaths } from '../../lib/stackPopupState';
import { beginStackRowDrag, moveStackRowDrag } from './nativeDragIntent';
import { operationErrorMessage, stackDropPathKey } from './stackBrowserHelpers';
import type { StackBrowserApi } from './stackBrowserApi';
import type { LocalDragSession, StackPopupCore } from './popupCore.svelte';

const STACK_PATHS_DRAG_TYPE = 'application/x-jasonshell-stack-paths';
/** A native drop that mirrors an HTML drop seen this recently is the same gesture delivered twice. */
const STACK_DROP_DELIVERY_GRACE_MS = 500;

/**
 * Drag and drop: the in-popup pointer gesture (row to folder move), the hand-off to a native
 * outbound drag when the pointer leaves the window, and inbound HTML and native drops.
 */
export class DragController {
  localDropTargetPath = $state<string | null>(null);

  private rowDragPath: string | null = null;
  private rowDragCapture: HTMLElement | null = null;
  private localDrag: LocalDragSession | null = null;
  private suppressRowClick = false;
  private lastHtmlDrop: { at: number; key: string } | null = null;

  constructor(private readonly core: StackPopupCore, private readonly api: StackBrowserApi) {}

  // ----- gesture lifecycle -----

  begin = (event: PointerEvent, entry: StackEntry): void => {
    const core = this.core;
    if (!event.isPrimary || event.button !== 0 || core.rowDragIntent) return;
    if (!this.canDropLocally() || core.pendingLocalDrop || core.outboundDragging) return;
    core.rowDragIntent = beginStackRowDrag({ pointerId: event.pointerId, button: event.button, buttons: event.buttons, x: event.clientX, y: event.clientY });
    this.rowDragPath = core.rowDragIntent ? entry.path : null;
  };

  resetOnPress = (event: PointerEvent): void => {
    if (!event.isPrimary || event.button !== 0) return;
    if (this.core.rowDragIntent?.pointerId === event.pointerId) this.clear();
    // Only a fresh pointer press unlatches suppression; keyboard clicks are independent.
    this.suppressRowClick = false;
  };

  clear(): void {
    const core = this.core;
    const pointerId = core.rowDragIntent?.pointerId;
    const capture = this.rowDragCapture;
    core.rowDragIntent = null;
    this.rowDragPath = null;
    this.rowDragCapture = null;
    this.localDrag = null;
    this.localDropTargetPath = null;
    if (pointerId !== undefined && capture?.hasPointerCapture(pointerId)) capture.releasePointerCapture(pointerId);
  }

  cancel(): void {
    this.clear();
    this.core.pendingLocalDrop = null;
  }

  cancelOnEscape = (event: KeyboardEvent): void => {
    if (event.key !== 'Escape' || (!this.core.rowDragIntent && !this.core.pendingLocalDrop)) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    this.cancel();
  };

  suppressTrailingClick = (event: MouseEvent): void => {
    if (!this.suppressRowClick || event.detail === 0) return;
    event.preventDefault();
    event.stopImmediatePropagation();
  };

  cancelPointer = (event: PointerEvent): void => {
    if (this.core.rowDragIntent?.pointerId !== event.pointerId) return;
    if (event.type === 'lostpointercapture' && event.target !== this.rowDragCapture) return;
    this.clear();
  };

  /** Whether a local drop is legitimate now; with a session, also whether that session still describes the visible list. */
  canDropLocally(session?: LocalDragSession): boolean {
    const core = this.core;
    return !core.disposed && !core.fileTransferPending && core.folderWatchVisible && !document.hidden && !core.loadingPath && !core.hasRetainedRows &&
      !!core.view.currentPath && core.view.entriesPath === core.view.currentPath &&
      !core.editorPath && !core.gitStatusPopupOpen && !core.rowMenu && !core.backgroundMenu &&
      !core.deleteConfirmation && !core.pendingEditorExit && core.createFolderDraft === null && core.renameDraft === null &&
      !core.fileOperationBusy &&
      (!session || (session.grid === core.dom.detailsGrid && session.grid.isConnected &&
        session.folderPath === core.view.currentPath && session.loadSequence === core.folderLoadSequence &&
        session.visibilityEpoch === core.popupVisibilityEpoch));
  }

  private selectedDragPaths(entry: StackEntry): string[] {
    const view = this.core.view;
    return view.selectedPaths.includes(entry.path) ? [...selectedStackPaths(view)] : [entry.path];
  }

  private startLocal(event: PointerEvent): LocalDragSession | null {
    const core = this.core;
    const grid = core.dom.detailsGrid;
    const entry = core.view.entries.find((item) => item.path === this.rowDragPath);
    if (!grid || !entry || !this.canDropLocally()) return null;
    const paths = this.selectedDragPaths(entry);
    if (!core.view.selectedPaths.includes(entry.path)) core.view = selectStackEntry(core.view, entry.path);
    this.suppressRowClick = true;
    // Capture only after threshold, on the stable grid rather than the virtual source row.
    grid.setPointerCapture(event.pointerId);
    this.rowDragCapture = grid;
    return {
      paths, grid, folderPath: core.view.currentPath,
      loadSequence: core.folderLoadSequence, visibilityEpoch: core.popupVisibilityEpoch,
      prepared: Promise.resolve().then(() => this.api.prepareLocalDrop(paths)).then(
        (requestId) => ({ requestId }), (error: unknown) => ({ error })
      )
    };
  }

  move = (event: PointerEvent): void => {
    const core = this.core;
    if (core.rowDragIntent?.pointerId !== event.pointerId) return;
    if (!(event.buttons & 1) || (this.localDrag && !this.rowDragCapture?.hasPointerCapture(event.pointerId))) {
      this.clear();
      return;
    }
    if (!this.localDrag && moveStackRowDrag(core.rowDragIntent, {
      pointerId: event.pointerId, buttons: event.buttons, x: event.clientX, y: event.clientY
    }).startNativeDrag) this.localDrag = this.startLocal(event);
    const session = this.localDrag;
    if (!session) return;
    if (!this.canDropLocally(session)) {
      this.clear();
    } else if (event.clientX < 0 || event.clientY < 0 || event.clientX >= window.innerWidth || event.clientY >= window.innerHeight) {
      this.clear();
      void this.handOffOutbound(session);
    } else {
      this.localDropTargetPath = this.dropTarget(session, event.clientX, event.clientY)?.path ?? null;
    }
  };

  private async handOffOutbound(session: LocalDragSession): Promise<void> {
    const core = this.core;
    core.outboundDragging = true;
    try {
      const outcome = await this.api.startFileDrag(session.paths);
      if (outcome.status === 'failed' || outcome.status === 'unsupported') {
        if (this.canDropLocally(session)) core.errorMessage = outcome.message || `Native file drag unavailable (${outcome.stage ?? 'unknown'})`;
      }
    } catch (error) {
      if (this.canDropLocally(session)) core.errorMessage = operationErrorMessage(error, 'Native file drag unavailable');
    } finally {
      core.outboundDragging = false;
    }
  }

  end = (event: PointerEvent): void => {
    const core = this.core;
    if (core.rowDragIntent?.pointerId !== event.pointerId) return;
    const session = this.localDrag;
    const { clientX, clientY } = event;
    const target = session && event.button === 0 && !(event.buttons & 1) && this.rowDragCapture?.hasPointerCapture(event.pointerId)
      ? this.dropTarget(session, clientX, clientY) : null;
    this.clear();
    if (session && target) {
      core.pendingLocalDrop = session;
      core.errorMessage = '';
      void this.finishLocalDrop(session, target, clientX, clientY);
    }
  };

  private async finishLocalDrop(session: LocalDragSession, target: StackEntry, x: number, y: number): Promise<void> {
    const core = this.core;
    const prepared = await session.prepared;
    if (core.pendingLocalDrop !== session) return;
    core.pendingLocalDrop = null;
    const liveTarget = this.dropTarget(session, x, y);
    if (!liveTarget || liveTarget.path !== target.path || liveTarget.id !== target.id) return;
    if ('error' in prepared) {
      core.errorMessage = operationErrorMessage(prepared.error, 'Move unavailable');
      return;
    }
    await core.c.ops.moveLocalDrop(session, prepared.requestId, liveTarget.path);
  }

  /** The folder row under the pointer that the dragged selection may legally be dropped on. */
  private dropTarget(session: LocalDragSession, x: number, y: number): StackEntry | null {
    const core = this.core;
    if (!this.canDropLocally(session)) return null;
    // Details rows sit directly in the body; Spread cells are gridcells inside per-cell rows.
    const row = document.elementFromPoint(x, y)?.closest<HTMLElement>('[role="row"][data-stack-entry-path], .stack-spread-cell[data-stack-entry-path]');
    const placed = row?.classList.contains('stack-spread-cell') ? true : row?.parentElement === core.dom.detailsBody;
    if (!row || row.getAttribute('aria-disabled') === 'true' || !placed || !session.grid.contains(row)) return null;
    const destination = core.view.entries.find((entry) => entry.path === row.dataset.stackEntryPath);
    if (!destination || destination.entryType !== 'Folder' || destination.isSymlink || destination.isReparsePoint ||
        destination.path === session.folderPath || session.paths.includes(destination.path) ||
        core.view.selectedPaths.includes(destination.path)) return null;
    return destination;
  }

  // ----- inbound drops -----

  handleNativeDrop = ({ paths }: Extract<DragDropEvent, { type: 'drop' }>): void => {
    const core = this.core;
    if (core.disposed || !paths.length) return;
    const keys = paths.map(stackDropPathKey);
    if (this.lastHtmlDrop?.key === JSON.stringify(keys.sort()) && performance.now() - this.lastHtmlDrop.at <= STACK_DROP_DELIVERY_GRACE_MS) return;
    void core.c.ops.pasteDroppedPaths(paths, core.view.currentPath, false);
  };

  private pathsFromDrop(event: DragEvent): string[] {
    const transfer = event.dataTransfer;
    if (!transfer) return [];
    const custom = transfer.getData(STACK_PATHS_DRAG_TYPE);
    if (custom) {
      try {
        const parsed = JSON.parse(custom);
        if (Array.isArray(parsed)) {
          return parsed.map((path) => normalizeDroppedPath(String(path))).filter(Boolean) as string[];
        }
      } catch {
        // Fall through to shared drag parsers.
      }
    }
    return folderPathsFromTransfer(transfer);
  }

  handleDropOver = (event: DragEvent, destinationEntry?: StackEntry): void => {
    if (destinationEntry && destinationEntry.entryType !== 'Folder') return;
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = event.shiftKey ? 'move' : 'copy';
  };

  handleDrop = async (event: DragEvent, destinationPath: string): Promise<void> => {
    event.preventDefault();
    event.stopPropagation();
    const paths = this.pathsFromDrop(event);
    const keys = paths.map(stackDropPathKey);
    if (!keys.length) return;
    this.lastHtmlDrop = { at: performance.now(), key: JSON.stringify(keys.sort()) };
    this.core.c.menus.closeMenus();
    await this.core.c.ops.pasteDroppedPaths(paths, destinationPath, event.shiftKey);
  };
}
