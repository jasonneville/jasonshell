import { openStackFolderInVscode, openStackItem, openStackTerminalHere, revealStackItem } from '../../lib/stackPopup';
import { detectTerminalQuickSelectTargets, type TerminalQuickSelectTarget } from './terminalQuickSelect';
import type { TerminalPaneRuntime } from './TerminalPaneRuntime.svelte';
import type { TerminalUiState } from './TerminalUiState.svelte';

export interface TerminalCommandHost {
  readonly activeRuntime: TerminalPaneRuntime | null;
  readonly ui: TerminalUiState;
  focusTerminal(): void;
}

/** Clipboard, command-history, cwd and Quick Select actions on the active pane. */
export class TerminalCommandActions {
  constructor(private readonly host: TerminalCommandHost) {}

  effectiveCwd(): string {
    const runtime = this.host.activeRuntime;
    return runtime?.session.cwd || runtime?.commandState?.cwd || runtime?.selectedCommand()?.cwd || '';
  }

  copySelection(): Promise<void> {
    return this.host.activeRuntime?.copySelection() ?? Promise.resolve();
  }

  paste(): Promise<void> {
    return this.host.activeRuntime?.paste() ?? Promise.resolve();
  }

  clear(): void {
    this.host.activeRuntime?.terminal?.clear();
  }

  async copySelectedCommand(): Promise<void> {
    const command = this.host.activeRuntime?.selectedCommand()?.commandText?.trim();
    if (command) await navigator.clipboard?.writeText(command).catch((error) => console.debug('Persistent terminal command copy unavailable', error));
  }

  async copySelectedCommandOutput(): Promise<void> {
    const runtime = this.host.activeRuntime;
    const record = runtime?.selectedCommand();
    if (!runtime || !record) return;
    const output = runtime.commandOutputText(record);
    if (output) await navigator.clipboard?.writeText(output).catch((error) => console.debug('Persistent terminal command output copy unavailable', error));
  }

  async rerunCommand(commandText?: string): Promise<void> {
    const runtime = this.host.activeRuntime;
    const command = (commandText ?? runtime?.selectedCommand()?.commandText)?.trim();
    if (runtime && command) await runtime.write(`${command}\r`);
  }

  async openCwdInFiles(): Promise<void> {
    const cwd = this.effectiveCwd();
    if (cwd) await revealStackItem(cwd).catch((error) => console.debug('Persistent terminal cwd reveal unavailable', error));
  }

  async openExternalTerminalHere(): Promise<void> {
    const cwd = this.effectiveCwd();
    if (cwd) await openStackTerminalHere(cwd).catch((error) => console.debug('Persistent terminal external open unavailable', error));
  }

  async openCwdInVscode(): Promise<void> {
    const cwd = this.effectiveCwd();
    if (cwd) await openStackFolderInVscode(cwd).catch((error) => console.debug('Persistent terminal VS Code open unavailable', error));
  }

  // ---- Quick Select ---------------------------------------------------------------------------------

  updateQuickSelectTargets(): void {
    const text = this.host.activeRuntime?.visibleText() ?? '';
    this.host.ui.quickSelectTargets = detectTerminalQuickSelectTargets(text, this.effectiveCwd());
  }

  toggleQuickSelect(): void {
    this.updateQuickSelectTargets();
    this.host.ui.quickSelectOpen = !this.host.ui.quickSelectOpen;
    this.host.focusTerminal();
  }

  showQuickSelect(): void {
    this.updateQuickSelectTargets();
    this.host.ui.quickSelectOpen = true;
  }

  async openQuickSelectTarget(target: TerminalQuickSelectTarget): Promise<void> {
    this.host.ui.quickSelectOpen = false;
    if (target.kind === 'url' || target.kind === 'localhost') {
      // No shell open command is authorised for this window, so URLs keep the browser's own safe window.open.
      window.open(target.target, '_blank', 'noopener,noreferrer');
    } else if (target.kind === 'windowsPath' || target.kind === 'relativePath' || target.kind === 'fileLine') {
      await openStackItem(target.target).catch((error) => console.debug('Persistent terminal target open unavailable', error));
    } else if (target.kind === 'gitHash' || target.kind === 'branch') {
      await navigator.clipboard?.writeText(target.target).catch(() => undefined);
    }
    this.host.focusTerminal();
  }

  async copyQuickSelectTarget(target: TerminalQuickSelectTarget): Promise<void> {
    await navigator.clipboard?.writeText(target.target).catch(() => undefined);
    this.host.ui.quickSelectOpen = false;
    this.host.focusTerminal();
  }
}
