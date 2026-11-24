import {
  copySearchText,
  launchAppPath,
  openSearchUrl,
  openShellPath,
  runControlPanel,
  runSearchQuickCommand,
  type SearchPanelResult
} from '../../lib/searchPanel';
import { activateTaskWindow, type TaskbarWindow } from '../../lib/taskbarWindows';
import { quickCommandIdForResult } from '../search/searchUxState';

export type SearchActivationDeps = {
  openWindows(): TaskbarWindow[];
  /** Surface an action failure in the search status line. */
  reportFailure(message: string): void;
  revealQuickCommand(commandId: string): Promise<void>;
  closePanel(): Promise<void>;
  /** Open the Settings panel (the old Control Plane row now lands here). */
  openSettings(): Promise<void>;
  loadCatalog(): Promise<void>;
  /** Re-run the current query (after the catalog refreshed). */
  rerunQuery(): void;
};

export function searchActionErrorMessage(prefix: string, error: unknown): string {
  const detail = error instanceof Error ? error.message : typeof error === 'string' ? error : '';
  return detail ? `${prefix}: ${detail}` : prefix;
}

/** Activation of a search result: one action at a time per row, a held or repeated Enter never acts twice. */
export class SearchActivator {
  readonly #inFlight = new Set<string>();
  readonly #deps: SearchActivationDeps;

  constructor(deps: SearchActivationDeps) {
    this.#deps = deps;
  }

  async #run<T>(resultId: string, failurePrefix: string, action: () => Promise<T>): Promise<{ value: T } | null> {
    if (this.#inFlight.has(resultId)) return null;
    this.#inFlight.add(resultId);
    try {
      return { value: await action() };
    } catch (error) {
      this.#deps.reportFailure(searchActionErrorMessage(failurePrefix, error));
      return null;
    } finally {
      this.#inFlight.delete(resultId);
    }
  }

  /** Activate, reporting any rejection instead of leaving it unhandled. */
  activate(result: SearchPanelResult | undefined, intent?: 'reveal'): Promise<void> {
    return this.#activate(result, intent).catch((error) => {
      console.error('Failed to activate search result', error);
      this.#deps.reportFailure(searchActionErrorMessage('Could not open the result', error));
    });
  }

  async #activate(result: SearchPanelResult | undefined, intent?: 'reveal') {
    if (!result) return;
    const deps = this.#deps;
    const quickCommandId = quickCommandIdForResult(result);
    if (quickCommandId !== null) {
      if (intent === 'reveal') {
        await deps.revealQuickCommand(quickCommandId);
        return;
      }
      const launch = await this.#run(result.id, 'Could not run the quick command', () => runSearchQuickCommand(quickCommandId));
      if (!launch) return;
      if (launch.value.outcome === 'openPanel') {
        await deps.revealQuickCommand(launch.value.commandId);
        return;
      }
    } else if (result.actionId === 'copyCalculatorResult' && result.copyText) {
      const text = result.copyText;
      if (!await this.#run(result.id, 'Could not copy the result', () => copySearchText(text))) return;
    } else if ((result.actionId === 'openWebUrl' || result.actionId === 'openBookmark') && result.url) {
      const url = result.url;
      if (!await this.#run(result.id, 'Could not open the link', () => openSearchUrl(url))) return;
    } else if (result.actionId === 'runControlPanel') {
      await runControlPanel(result.actionArgs);
    } else if (result.path && (result.providerId === 'everything' || result.providerId === 'local')) {
      await openShellPath(result.path as string);
    } else if (result.kind === 'app') {
      if (!result.path) throw new Error('This app result has no launch path');
      await launchAppPath(result.path);
    } else if (result.kind === 'window') {
      const taskWindow = deps.openWindows().find((item) => result.id === `window:${item.hwnd}`);
      if (taskWindow) await activateTaskWindow(taskWindow.hwnd);
    } else if (result.kind === 'folder' || result.kind === 'file') {
      await openShellPath(result.path ?? result.id.replace('folder:', ''));
    } else if (result.kind === 'setting' && result.path) {
      await openShellPath(result.path);
    } else if (result.id === 'command:refresh-search') {
      await deps.loadCatalog();
      deps.rerunQuery();
    } else if (result.id === 'command:open-settings') {
      await deps.openSettings();
    } else if (result.id === 'command:hide-search') {
      await deps.closePanel();
      return;
    }
    await deps.closePanel();
    await deps.loadCatalog();
  }
}
