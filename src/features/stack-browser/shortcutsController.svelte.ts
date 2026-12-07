import { selectAllStackEntries } from '../../lib/stackPopupState';
import type { StackPopupCore } from './popupCore.svelte';

type NavigationTarget = { handleMouseNavigation(direction: -1 | 1): unknown };

function isEditableKeyTarget(target: EventTarget | null): boolean {
  if (target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement) return true;
  return target instanceof HTMLElement && (target.isContentEditable || Boolean(target.closest('.inline-editor, [contenteditable="true"]')));
}

/** A native control in the grid chrome (Details sort headers, the Spread sort bar): Enter/Space/typing belong to it, not to the rows. */
function isGridChromeControl(target: EventTarget | null): boolean {
  return target instanceof Element && Boolean(target.closest('[role="columnheader"], .stack-spread-sort'));
}

function isToolbarButton(target: EventTarget | null): boolean {
  const button = target instanceof Element ? target.closest('button') : null;
  return !!button && Boolean(button.closest('.stack-toolbar, .stack-folder-view'));
}

/** Window-level keyboard shortcuts and mouse back/forward routing, layered by whatever owns input right now. */
export class ShortcutsController {
  /** The confirmation dialogs, bound by the surface so mouse back/forward reaches the topmost one. */
  deleteDialog: NavigationTarget | undefined = undefined;
  exitDialog: NavigationTarget | undefined = undefined;

  constructor(private readonly core: StackPopupCore) {}

  handleKeydown = (event: KeyboardEvent): void => {
    const core = this.core;
    const { ops, selection, menus, routing, entryEdit, exit } = core.c;
    if (event.ctrlKey && event.key.toLowerCase() === 'z') {
      if (event.defaultPrevented || event.repeat || event.isComposing || event.keyCode === 229 ||
          event.metaKey || event.altKey || event.shiftKey || event.composedPath().some(isEditableKeyTarget) ||
          !core.canUndoMove || core.fileTransferPending || core.disposed || document.hidden) return;
      event.preventDefault();
      void ops.undoLast();
      return;
    }
    if (core.editorPath || core.gitStatusPopupOpen || isEditableKeyTarget(event.target)) return;

    if (core.deleteConfirmation) {
      if (event.key === 'Escape') {
        event.preventDefault();
        ops.cancelDelete();
      }
      return;
    }

    const primary = event.ctrlKey || event.metaKey;
    const key = event.key.toLowerCase();
    // Let the focused sort-header button handle its own activation (no preventDefault, so the native click sorts).
    if (isGridChromeControl(event.target) && (event.key === 'Enter' || (!primary && !event.altKey && event.key.length === 1))) return;
    // Enter/Space on a toolbar button (view toggle, actions) belong to the button's native click.
    if ((event.key === 'Enter' || event.key === ' ') && isToolbarButton(event.target)) return;
    // Spread owns its arrows/Page keys, live type-to-filter and query editing; everything else is shared.
    if (core.c.spread.handleKeydown(event)) return;
    const entries = core.entries;
    if (event.key === 'Escape') {
      event.preventDefault();
      if (core.createFolderDraft !== null || core.renameDraft !== null) {
        entryEdit.cancel();
      } else if (menus.openWithOpen) {
        // Hover does not move focus into the menu; preserve that focus on Escape.
        menus.closeOpenWith();
      } else if (core.rowMenu || core.backgroundMenu) {
        menus.closeMenus();
      } else {
        exit.closePopup();
      }
    } else if (event.key === 'Enter' && core.selectedEntry) {
      event.preventDefault();
      void routing.activateEntry(core.selectedEntry);
    } else if (event.key === 'Delete') {
      event.preventDefault();
      ops.deleteSelected();
    } else if (event.key === 'ArrowDown') {
      event.preventDefault();
      selection.selectAdjacent(1);
    } else if (event.altKey && event.key === 'ArrowUp') {
      event.preventDefault();
      void routing.navigateParent();
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      selection.selectAdjacent(-1);
    } else if (primary && key === 'c') {
      event.preventDefault();
      void ops.copySelected(false);
    } else if (primary && key === 'x') {
      event.preventDefault();
      void ops.copySelected(true);
    } else if (primary && key === 'v') {
      event.preventDefault();
      void ops.pasteIntoCurrentFolder();
    } else if (primary && event.shiftKey && key === 'n') {
      event.preventDefault();
      entryEdit.beginCreateFolder();
    } else if (primary && key === 'a') {
      event.preventDefault();
      core.view = selectAllStackEntries(core.view);
    } else if (event.key === 'Backspace') {
      event.preventDefault();
      void routing.navigateParent();
    } else if (event.key === 'Home') {
      event.preventDefault();
      selection.selectByIndex(0, event.shiftKey);
    } else if (event.key === 'End') {
      event.preventDefault();
      selection.selectByIndex(entries.length - 1, event.shiftKey);
    } else if (event.key === 'PageDown') {
      event.preventDefault();
      selection.selectByIndex((selection.selectedIndex() < 0 ? 0 : selection.selectedIndex()) + 10, event.shiftKey);
    } else if (event.key === 'PageUp') {
      event.preventDefault();
      selection.selectByIndex((selection.selectedIndex() < 0 ? entries.length - 1 : selection.selectedIndex()) - 10, event.shiftKey);
    } else if (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')) {
      event.preventDefault();
      const entry = core.selectedEntry ?? entries[0];
      if (entry) menus.openRowMenu(entry, 24, 72);
    } else if (event.key === 'F2') {
      event.preventDefault();
      entryEdit.beginRename();
    } else if (!event.ctrlKey && !event.metaKey && !event.altKey && event.key.length === 1) {
      selection.typeToSelect(event.key);
    }
  };

  /** Mouse back/forward: the topmost layer that owns navigation consumes it. */
  handleMouseNavigation = (event: MouseEvent): void => {
    if ((event as PointerEvent).pointerType !== 'mouse' || (event.button !== 3 && event.button !== 4)) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    const direction = event.button === 3 ? -1 : 1;
    const core = this.core;
    const { panes, exit, menus, entryEdit, routing, git } = core.c;
    if (core.pendingEditorExit) { this.exitDialog?.handleMouseNavigation(direction); return; }
    if (core.deleteConfirmation) { this.deleteDialog?.handleMouseNavigation(direction); return; }
    if (core.editorPath) {
      // Pane still loading or failed to load: no child exists, so Back leaves via the shared exit path.
      if (panes.textEditor) panes.textEditor.handleMouseNavigation(direction);
      else if (direction === -1) exit.requestClose(false);
      return;
    }
    if (core.gitStatusPopupOpen) {
      if (panes.gitPanel) panes.gitPanel.handleMouseNavigation(direction);
      else if (direction === -1) git.closeStatusPopup();
      return;
    }
    if (core.rowMenu || core.backgroundMenu) { if (direction === -1) menus.closeMenus(); return; }
    if (core.renameDraft !== null || core.createFolderDraft !== null) { if (direction === -1) entryEdit.cancel(); return; }
    if (direction === -1 ? core.canGoBack : core.canGoForward) void routing.navigateHistory(direction);
  };

  suppressMouseNavigationCompatibility = (event: MouseEvent): void => {
    if (event.button !== 3 && event.button !== 4) return;
    // WebView compatibility events must not perform browser history or reach
    // outside-click handlers after pointerdown has already resolved the owner.
    event.preventDefault();
    event.stopImmediatePropagation();
  };
}
