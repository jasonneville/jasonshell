import type { Component } from 'svelte';
import { createLatest } from '../../lib/latest';
import type { StackPopupCore } from './popupCore.svelte';

/** The public surface the popup uses on the lazily mounted panes (bound with `bind:this`). */
export type StackTextEditorHandle = {
  hasPendingFileOperation?(): boolean;
  handleMouseNavigation(direction: -1 | 1): 'consumed' | 'unhandled';
};
export type StackGitPanelHandle = {
  handleMouseNavigation(direction: -1 | 1): 'consumed' | 'unhandled';
};

/**
 * The editor (CodeMirror) and Git panes load with import() on first use so neither lands in the
 * Stack surface chunk. A failed import is cached by the browser for the same specifier, so Retry may
 * keep failing until reload; Back and Escape always leave a pane that is loading or failed.
 */
export class LazyPanesController {
  private readonly core: StackPopupCore;

  EditorPane = $state.raw<Component<any, StackTextEditorHandle> | null>(null);
  GitPane = $state.raw<Component<any, StackGitPanelHandle> | null>(null);
  private editorLoadFailed = $state(false);
  private gitLoadFailed = $state(false);

  /** Shown only while the pane it belongs to is wanted; a new load always starts clean. */
  editorError = $derived.by(() => this.core.editorPath !== null && this.editorLoadFailed);
  gitError = $derived.by(() => this.core.gitStatusPopupOpen && this.gitLoadFailed);

  /**
   * Instances of the mounted panes, bound by the view with `bind:this` on a dynamically imported
   * component (whose instance type is erased to `{}`, hence the explicit handle casts at use sites).
   */
  textEditor: StackTextEditorHandle | null | undefined = undefined as never;
  gitPanel: StackGitPanelHandle | null | undefined = undefined as never;

  private readonly editorLoads = createLatest();
  private readonly gitLoads = createLatest();

  constructor(core: StackPopupCore) {
    this.core = core;
  }

  loadEditorPane = (): void => {
    if (this.EditorPane) return;
    this.editorLoadFailed = false;
    const token = this.editorLoads.begin();
    import('../../components/StackTextEditor.svelte').then((module) => {
      if (!this.core.disposed) this.EditorPane = module.default as unknown as Component<any, StackTextEditorHandle>;
    }).catch((error) => {
      console.error('Failed to load Stack editor', error);
      if (!this.core.disposed && this.editorLoads.isCurrent(token) && this.core.editorPath) this.editorLoadFailed = true;
    });
  };

  loadGitPane = (): void => {
    if (this.GitPane) return;
    this.gitLoadFailed = false;
    const token = this.gitLoads.begin();
    import('../../components/StackGitPanel.svelte').then((module) => {
      if (!this.core.disposed) this.GitPane = module.default as unknown as Component<any, StackGitPanelHandle>;
    }).catch((error) => {
      console.error('Failed to load Stack Git panel', error);
      if (!this.core.disposed && this.gitLoads.isCurrent(token) && this.core.gitStatusPopupOpen) this.gitLoadFailed = true;
    });
  };

  /** Escape leaves a pane that is still loading or failed, as it does once mounted (no child owns the key yet). */
  handlePendingPaneEscape = (event: KeyboardEvent): void => {
    if (event.key !== 'Escape' || event.defaultPrevented) return;
    const core = this.core;
    if (core.editorPath && !this.EditorPane) {
      event.preventDefault();
      core.c.exit.requestClose(false);
    } else if (!core.editorPath && core.gitStatusPopupOpen && !this.GitPane) {
      event.preventDefault();
      core.c.git.closeStatusPopup();
    }
  };

  /** Svelte attachment: put keyboard focus on a pending/error placeholder so Escape reaches the window handler. */
  focusPlaceholder = (node: HTMLElement): void => {
    node.focus({ preventScroll: true });
  };
}
