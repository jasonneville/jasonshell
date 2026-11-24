import { operationErrorMessage } from './stackBrowserHelpers';
import type { StackBrowserApi } from './stackBrowserApi';
import type { StackPopupCore } from './popupCore.svelte';

/**
 * One-shot shell actions on the selection or current folder (reveal, properties, pin, VS Code,
 * terminal, clipboard text). Each closes the menus, runs, and reports failure in the status line.
 */
export class EntryActionsController {
  constructor(private readonly core: StackPopupCore, private readonly api: StackBrowserApi) {}

  private async run(action: () => Promise<unknown>, logLabel: string, fallback: string): Promise<void> {
    try {
      await action();
      this.core.errorMessage = '';
    } catch (error) {
      console.error(logLabel, error);
      this.core.errorMessage = operationErrorMessage(error, fallback);
    }
  }

  openTerminalHere = async (): Promise<void> => {
    const core = this.core;
    core.c.menus.closeMenus();
    const path = core.currentPath;
    if (!path) return;
    await this.run(() => this.api.openTerminalHere(path), 'Failed to open terminal here', 'Open Terminal Here unavailable');
  };

  openSelectedFolderInVscode = async (): Promise<void> => {
    const core = this.core;
    core.c.menus.closeMenus();
    const entry = core.selectedEntry;
    if (!entry || entry.entryType !== 'Folder') return;
    await this.run(() => this.api.openFolderInVscode(entry.path), 'Failed to open folder in VS Code', 'Open in VS Code unavailable');
  };

  openCurrentFolderInVscode = async (): Promise<void> => {
    const core = this.core;
    core.c.menus.closeMenus();
    const path = core.currentPath;
    if (!path) return;
    await this.run(() => this.api.openFolderInVscode(path), 'Failed to open current folder in VS Code', 'Open in VS Code unavailable');
  };

  copyText = async (text: string, fallback: string): Promise<void> => {
    this.core.c.menus.closeMenus();
    if (!text) return;
    await this.run(() => navigator.clipboard.writeText(text), 'Failed to copy stack browser text', fallback);
  };

  revealSelected = async (): Promise<void> => {
    const core = this.core;
    core.c.menus.closeMenus();
    const entry = core.selectedEntry;
    if (!entry) return;
    await this.run(() => this.api.revealItem(entry.path), 'Failed to reveal stack item', 'Reveal unavailable');
  };

  pinSelectedFolder = async (): Promise<void> => {
    const core = this.core;
    core.c.menus.closeMenus();
    const entry = core.selectedEntry;
    if (!entry || entry.entryType !== 'Folder') return;
    await this.run(() => this.api.pinFolder(entry.path), 'Failed to pin stack folder', 'Pin unavailable');
  };

  pinCurrentFolder = async (): Promise<void> => {
    const core = this.core;
    core.c.menus.closeMenus();
    const path = core.currentPath;
    if (!path) return;
    await this.run(() => this.api.pinFolder(path), 'Failed to pin current stack folder', 'Pin unavailable');
  };

  showSelectedProperties = async (): Promise<void> => {
    const core = this.core;
    core.c.menus.closeMenus();
    const entry = core.selectedEntry;
    if (!entry) return;
    await this.run(() => this.api.showProperties(entry.path), 'Failed to show stack item properties', 'Properties unavailable');
  };

  showCurrentFolderProperties = async (): Promise<void> => {
    const core = this.core;
    core.c.menus.closeMenus();
    const path = core.currentPath;
    if (!path) return;
    await this.run(() => this.api.showProperties(path), 'Failed to show current folder properties', 'Properties unavailable');
  };
}
