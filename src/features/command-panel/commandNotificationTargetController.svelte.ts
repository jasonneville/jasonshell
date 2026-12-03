import { tick } from 'svelte';
import {
  mergeQuickCommandRunHistoryEntries,
  readQuickCommandHistory,
  type QuickCommandEntry,
  type QuickCommandRunHistoryEntry
} from '../../lib/quickCommands';
import { takeQuickCommandNotificationTarget, type QuickCommandRunTarget } from '../../lib/quickCommandNotification';
import type { CommandEditorModel } from './commandEditor';
import type { CommandHistoryController } from './commandHistoryController.svelte';

type Tab = 'output' | 'history' | 'edit';

export type NotificationTargetHost = {
  isDisposed(): boolean;
  entries(): readonly QuickCommandEntry[];
  editor(): CommandEditorModel;
  activeTab(): Tab;
  select(entry: QuickCommandEntry): void;
  showTab(tab: Tab): void;
  setPanelError(message: string): void;
  /** Anything in progress (a draft, a save, a dialog, the run form) that a deep link must not throw away. */
  navigationBlocked(): boolean;
  openForm(entry: QuickCommandEntry): void;
  panelElement(): HTMLElement | undefined;
  history: CommandHistoryController;
};

/**
 * Notification and search deep links: pulls the pending target from Rust on every wake, then reveals the command,
 * opens its run form (`focusInputs`) or opens the notified run in History, never over work in progress.
 */
export class CommandNotificationTargetController {
  /** Target processing holds back pushed history frames (it reads authoritatively itself). */
  processing = false;
  #visibilityRevision = 0;
  #wake = 0;
  readonly #host: NotificationTargetHost;

  constructor(host: NotificationTargetHost) {
    this.#host = host;
  }

  /** The panel was hidden or closed: a target read in flight no longer applies. */
  invalidate() {
    ++this.#visibilityRevision;
  }

  /** Pull and open pending targets until no wake arrived during processing. */
  pull = async (entriesReady: Promise<unknown>) => {
    ++this.#wake;
    if (this.#host.isDisposed() || this.processing) return;
    this.processing = true;
    let wake: number;
    do {
      wake = this.#wake;
      const visibilityRevision = this.#visibilityRevision;
      const isCurrent = () => !this.#host.isDisposed() && visibilityRevision === this.#visibilityRevision;
      try {
        const target = await takeQuickCommandNotificationTarget();
        if (target) {
          await entriesReady;
          if (isCurrent()) await this.openNotificationTarget(target, isCurrent);
        }
      } catch {
        if (isCurrent()) this.#host.setPanelError('Could not open the notified run. Find it in History.');
      }
    } while (!this.#host.isDisposed() && wake !== this.#wake);
    this.processing = false;
    this.#host.history.resumeFeed();
  };

  async openNotificationTarget(target: QuickCommandRunTarget, isCurrent: () => boolean) {
    const host = this.#host;
    const history = host.history;
    const initialEditor = host.editor();
    const initialTab = host.activeTab();
    const matchesTarget = (run: QuickCommandRunHistoryEntry) => run.commandId === target.commandId && run.runId === target.runId;
    const preserveEdit = () => host.setPanelError('Finish or cancel the current edit, then find the notified run in History.');
    // Search reveals a command without naming a run; there is no output to open.
    if (!target.runId) {
      const entry = host.entries().find((item) => item.id === target.commandId);
      if (!entry) host.setPanelError('That quick command is no longer available.');
      else if (host.navigationBlocked()) {
        if (host.editor().id !== entry.id) host.setPanelError(`Finish or cancel the current edit, then select ${entry.label}.`);
      } else {
        host.select(entry);
        host.showTab('output');
        // Search or a hotkey on a command with declared inputs: open its form with focus inside.
        if (target.focusInputs && entry.inputs?.length) host.openForm(entry);
      }
      return;
    }
    if (host.navigationBlocked()) { preserveEdit(); return; }

    let allRuns: QuickCommandRunHistoryEntry[];
    let historyRevision: number;
    do {
      historyRevision = history.readRevision;
      allRuns = await readQuickCommandHistory();
      if (!isCurrent()) return;
      if (host.editor() !== initialEditor || host.activeTab() !== initialTab || host.navigationBlocked()) { preserveEdit(); return; }
      // Start a fresh authoritative read if another refresh was issued after ours.
    } while (historyRevision !== history.readRevision);
    const entry = host.entries().find((item) => item.id === target.commandId);
    const run = allRuns.find((item) => !item.running && matchesTarget(item));
    const snapshot = mergeQuickCommandRunHistoryEntries(history.allHistory, allRuns);
    if (!entry || !run || !snapshot.some(matchesTarget)) {
      host.setPanelError('The notified run is no longer available.');
      return;
    }

    host.select(entry);
    host.showTab('history');
    history.showNotifiedRun(snapshot, matchesTarget, run);
    await tick();
    if (!isCurrent() || host.editor().id !== target.commandId || host.activeTab() !== 'history') return;
    const rowIndex = history.history.findIndex(matchesTarget);
    if (rowIndex !== -1) {
      host.panelElement()?.querySelectorAll<HTMLElement>('.command-history-run')[rowIndex]?.scrollIntoView?.({ block: 'nearest', behavior: 'instant' });
    }
  }
}
