import { applyStackFolderListing, selectStackEntry } from '../../lib/stackPopupState';
import { stackBrowserCreatedTextFileRenamePlan } from './viewModel';
import { operationErrorMessage } from './stackBrowserHelpers';
import type { StackBrowserApi } from './stackBrowserApi';
import type { StackPopupCore } from './popupCore.svelte';

/** Inline "New folder", "New text file" and "Rename" editing. The drafts live on the core (they gate drag and undo). */
export class EntryEditController {
  constructor(private readonly core: StackPopupCore, private readonly api: StackBrowserApi) {}

  private focusInput(): void {
    const core = this.core;
    window.requestAnimationFrame(() => {
      core.dom.editorInput?.focus();
      core.dom.editorInput?.select();
    });
  }

  cancel = (): void => {
    this.core.createFolderDraft = null;
    this.core.renameDraft = null;
  };

  setDraft(value: string): void {
    if (this.core.createFolderDraft !== null) this.core.createFolderDraft = value;
    else this.core.renameDraft = value;
  }

  beginCreateFolder = (): void => {
    const core = this.core;
    core.c.menus.closeMenus();
    if (!core.currentPath) return;
    core.renameDraft = null;
    core.createFolderDraft = 'New Folder';
    this.focusInput();
  };

  beginRename = (): void => {
    const core = this.core;
    core.c.menus.closeMenus();
    const entry = core.selectedEntry;
    if (!entry) return;
    core.createFolderDraft = null;
    core.renameDraft = entry.name;
    this.focusInput();
  };

  /** Submit whichever inline editor is open. */
  submit = (): void => {
    if (this.core.createFolderDraft !== null) void this.createFolder();
    else void this.renameSelected();
  };

  async createFolder(): Promise<void> {
    const core = this.core;
    core.c.menus.closeMenus();
    if (!core.currentPath || core.createFolderDraft === null) return;
    const name = core.createFolderDraft.trim();
    if (!name) return;

    const refreshGit = core.c.git.captureInvalidation();
    try {
      const createdEntry = await this.api.newFolder(core.currentPath, name);
      refreshGit();
      const listing = await this.api.listFolder(core.currentPath);
      core.view = selectStackEntry(applyStackFolderListing(core.view, core.currentPath, listing), createdEntry.path);
      core.createFolderDraft = null;
      core.errorMessage = '';
    } catch (error) {
      console.error('Failed to create stack folder', error);
      core.errorMessage = operationErrorMessage(error, 'New folder unavailable');
    }
  }

  beginCreateTextFile = async (): Promise<void> => {
    const core = this.core;
    core.c.menus.closeMenus();
    if (!core.currentPath) return;
    const refreshGit = core.c.git.captureInvalidation();
    try {
      const created = await this.api.newTextFile(core.currentPath);
      refreshGit();
      const listing = await this.api.listFolder(core.currentPath);
      core.view = applyStackFolderListing(core.view, core.currentPath, listing);
      const renamePlan = stackBrowserCreatedTextFileRenamePlan(created);
      core.view = selectStackEntry(core.view, renamePlan.selectedPath);
      core.createFolderDraft = null;
      core.renameDraft = renamePlan.renameDraft;
      core.errorMessage = '';
      core.c.viewport.updateSoon();
      if (renamePlan.focusTarget === 'inline-editor') this.focusInput();
    } catch (error) {
      console.error('Failed to create text file', error);
      core.errorMessage = operationErrorMessage(error, 'New Text File unavailable');
    }
  };

  async renameSelected(): Promise<void> {
    const core = this.core;
    core.c.menus.closeMenus();
    const entry = core.selectedEntry;
    if (!entry || core.renameDraft === null) return;
    const nextName = core.renameDraft.trim();
    if (!nextName || nextName === entry.name) return;

    const refreshGit = core.c.git.captureInvalidation();
    try {
      const renamedEntry = await this.api.renameItem(entry.path, nextName);
      refreshGit();
      const listing = await this.api.listFolder(core.currentPath);
      core.view = selectStackEntry(applyStackFolderListing(core.view, core.currentPath, listing), renamedEntry.path);
      core.renameDraft = null;
      core.errorMessage = '';
    } catch (error) {
      console.error('Failed to rename stack item', error);
      core.errorMessage = operationErrorMessage(error, 'Rename unavailable');
    }
  }
}
