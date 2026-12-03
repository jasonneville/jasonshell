import {
  copySearchText,
  launchAppPath,
  openSearchUrl,
  openShellPath,
  runControlPanel,
  runSearchQuickCommand,
  type SearchPanelResult
} from '../../lib/searchPanel';
import type { ActionFollowUp, ResultActionId } from '../../ipc/bindings.js';
import { activateTaskWindow, type TaskbarWindow } from '../../lib/taskbarWindows';
import { quickCommandIdForResult } from '../search/searchUxState';
import { noteSearchActivation, runSearchAction } from './topBarSearchActions';

export type SearchActivationDeps = {
  openWindows(): TaskbarWindow[];
  /** Surface an action failure in the search status line. */
  reportFailure(message: string): void;
  revealQuickCommand(commandId: string, options?: { focusInputs?: boolean }): Promise<void>;
  openStackPath(path: string): Promise<void>;
  closePanel(): Promise<void>;
  /** Open the Settings panel (the old Control Plane row now lands here). */
  openSettings(): Promise<void>;
  /** Re-run the current query (the catalog itself follows the taskbar feeds). */
  rerunQuery(): void;
  /** Sequence of the search that supplied the rows; Rust re-resolves a row only against it. */
  resultsSequence(): number;
};

/** Rows whose default action only Rust can carry out: it alone holds the text, the target window or the manifest. */
function rustDefaultAction(result: SearchPanelResult): ResultActionId | null {
  if (result.kind === 'clipboard') return 'copy';
  if (result.kind === 'windowAction') return 'run';
  return result.providerId === 'plugins' && result.kind === 'command' ? 'run' : null;
}

let activationCounter = 0;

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
    const rustAction = rustDefaultAction(result);
    if (rustAction !== null) {
      const run = await this.#run(result.id, 'Could not open the result', () => runSearchAction({
        requestId: `activate-${(activationCounter += 1)}`,
        resultId: result.id,
        recordKey: result.recordKey ?? '',
        sequence: deps.resultsSequence(),
        actionId: rustAction
      }));
      if (!run) return;
      if (run.value.outcome !== 'done') {
        deps.reportFailure(run.value.outcome === 'refused' ? run.value.message : run.value.prompt);
        return;
      }
      if (run.value.followUp) await this.followUp(run.value.followUp);
      else await deps.closePanel();
      return;
    }
    const quickCommandId = quickCommandIdForResult(result);
    if (quickCommandId !== null) {
      if (intent === 'reveal') {
        await deps.revealQuickCommand(quickCommandId);
        return;
      }
      const launch = await this.#run(result.id, 'Could not run the quick command', () => runSearchQuickCommand(quickCommandId));
      if (!launch) return;
      if (launch.value.outcome === 'openPanel') {
        // Only a declared-inputs outcome opens the form; a runtime prompt (or an older backend) is a plain reveal.
        if (launch.value.reason === 'declaredInputs') await deps.revealQuickCommand(launch.value.commandId, { focusInputs: true });
        else await deps.revealQuickCommand(launch.value.commandId);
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
    } else if (result.id === 'command:hide-search') {
      await deps.closePanel();
      return;
    } else {
      await this.#runBuiltin(result.id);
    }
    // Before the panel hides: Rust forgets the rows with it.
    noteSearchActivation({ sequence: deps.resultsSequence(), rowId: result.id, recordKey: result.recordKey ?? '' });
    await deps.closePanel();
  }

  /** Finish a Rust action whose last step is anchored to this bar's own controls. */
  async followUp(step: ActionFollowUp): Promise<void> {
    try {
      if (step.kind === 'revealQuickCommand') {
        const focusInputs = (step as { focusInputs?: unknown }).focusInputs === true;
        if (focusInputs) await this.#deps.revealQuickCommand(step.commandId, { focusInputs: true });
        else await this.#deps.revealQuickCommand(step.commandId);
      } else if (step.kind === 'openInStack') {
        await this.#deps.openStackPath(step.path);
      } else {
        await this.#runBuiltin(step.commandId);
        await this.#deps.closePanel();
      }
    } catch (error) {
      console.error('Failed to finish a search action', error);
      this.#deps.reportFailure(searchActionErrorMessage('Could not finish the action', error));
    }
  }

  async #runBuiltin(commandId: string) {
    if (commandId === 'command:refresh-search') {
      this.#deps.rerunQuery();
    } else if (commandId === 'command:open-settings') {
      await this.#deps.openSettings();
    }
  }
}
