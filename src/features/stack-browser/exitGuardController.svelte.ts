import {
  beginBasicTextEditorExit,
  cancelPendingEditorExit,
  takePendingEditorExit,
  type BasicTextEditorExitAction
} from './basicTextEditorExit';
import type { StackBrowserApi } from './stackBrowserApi';
import type { StackPopupCore } from './popupCore.svelte';

/**
 * Leaving the basic text editor (navigation, popup close, back) goes through one gate: a dirty
 * editor parks the action behind the discard prompt; a clean one is dismissed and the action runs.
 */
export class ExitGuardController {
  /** Where focus returns when the discard prompt closes. */
  focusOrigin = $state.raw<HTMLElement | null>(null);

  constructor(private readonly core: StackPopupCore, private readonly api: StackBrowserApi) {}

  handleDirtyChange = (dirty: boolean): void => {
    this.core.editorDirty = dirty;
  };

  /** The editor's own dismiss (Back/Escape/Close): same gate, then focus returns to the list. */
  requestClose = (dirty: boolean): void => {
    this.core.editorDirty = dirty;
    void this.request(() => {
      this.core.c.viewport.focusGrid();
    });
  };

  dismissEditor(): void {
    this.core.editorPath = null;
    this.core.editorDirty = false;
  }

  /**
   * Run `action` once the editor can be left. `onCancel` runs instead when the action is
   * dropped (discard prompt cancelled, another exit already pending, or a file operation is running).
   */
  async request(action: BasicTextEditorExitAction, onCancel?: () => void): Promise<void> {
    const core = this.core;
    if (core.c.panes.textEditor?.hasPendingFileOperation?.()) {
      core.errorMessage = 'Wait for the editor operation to finish before closing.';
      onCancel?.();
      return;
    }
    const request = beginBasicTextEditorExit(
      core.pendingEditorExit, Boolean(core.editorPath), core.editorDirty, action, () => this.dismissEditor(), onCancel
    );
    core.pendingEditorExit = request.state;
    if (request.completion) {
      await request.completion;
      return;
    }
    if (!request.accepted) {
      onCancel?.();
      return;
    }
    this.focusOrigin = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  }

  cancel = (): void => {
    const pending = this.core.pendingEditorExit;
    this.core.pendingEditorExit = cancelPendingEditorExit(pending);
    pending?.onCancel?.();
  };

  confirm = async (): Promise<void> => {
    const pending = takePendingEditorExit(this.core.pendingEditorExit);
    this.core.pendingEditorExit = pending.state;
    const action = pending.action;
    if (!action) return;
    this.dismissEditor();
    await action();
  };

  /** The popup's close button, Escape and native close request. */
  closePopup = (): void => {
    const core = this.core;
    void this.request(async () => {
      core.c.watch.suspend();
      // A Git pane still loading or failed must not mount into a hidden popup.
      if (core.gitStatusPopupOpen && !core.c.panes.GitPane) core.c.git.closeStatusPopup();
      await this.api.hidePopup();
    }).catch((error) => {
      console.error('Failed to hide stack popup', error);
    });
  };
}
