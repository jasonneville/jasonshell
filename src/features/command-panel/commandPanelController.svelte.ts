import { tick } from 'svelte';
import { IPC_EVENTS } from '../../ipc/events.js';
import { listenHere, subscribeAll } from '../../ipc/subscriptions';
import { hideCommandPanel, pickQuickCommandArtifactLocation } from '../../lib/commandPanel';
import {
  QUICK_COMMAND_ORDER_LEGACY,
  QUICK_COMMAND_ORDER_VERSION,
  loadQuickCommandsSettings,
  mergeQuickCommandRunHistoryEntries,
  nextUniqueQuickCommandId,
  openQuickCommandArtifactLocation,
  readQuickCommandHistory,
  saveQuickCommandsSettings,
  sortQuickCommandsForLegacyMigration,
  type QuickCommandEntry,
  type QuickCommandRunHistoryEntry,
  type QuickCommandRunUpdatedEvent
} from '../../lib/quickCommands';
import { stateFeed } from '../../lib/stateFeed.svelte';
import { takeQuickCommandNotificationTarget, type QuickCommandRunTarget } from '../../lib/quickCommandNotification';
import {
  DEFAULT_LIST_WIDTH,
  blankEditor,
  cloneEntries,
  cloneSettings,
  duplicateEditorFor,
  editorForEntry,
  editorIsDirty,
  entryFromEditor,
  validateEditor,
  type CommandEditorModel,
  type SettingsSnapshot
} from './commandEditor';
import { CommandHistoryController } from './commandHistoryController.svelte';
import { CommandReorderController } from './commandReorderController.svelte';
import { SettingsMutationQueue } from './settingsMutationQueue.svelte';

export type CommandPanelTab = 'configuration' | 'previousRuns';

const LIST_WIDTH_MIN = 128;
const LIST_WIDTH_MAX = 420;
const CONTEXT_MENU_WIDTH = 172;
const CONTEXT_MENU_HEIGHT = 92;

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/**
 * State and behaviour of the Quick Commands panel: the saved-command list and editor, settings
 * saves, delete confirmation, the context menu, pane resize and notification deep links. Run
 * history and ordering are delegated to their own controllers.
 */
export class CommandPanelController {
  entries = $state.raw<QuickCommandEntry[]>([]);
  loading = $state(true);
  panelError = $state('');
  formErrors = $state<string[]>([]);
  editor = $state.raw<CommandEditorModel>(blankEditor());
  activeTab = $state<CommandPanelTab>('configuration');
  listWidth = $state(DEFAULT_LIST_WIDTH);
  contextEntry = $state.raw<QuickCommandEntry | null>(null);
  contextMenuPosition = $state.raw({ x: 16, y: 112 });
  deleteConfirmation = $state.raw<QuickCommandEntry | null>(null);
  deleteBusy = $state(false);
  artifactPickerBusy = $state(false);
  artifactOpenBusy = $state(false);

  // Elements bound by the views.
  panelElement = $state<HTMLDivElement>();
  commandListElement = $state<HTMLUListElement | null>(null);
  contextMenuElement = $state<HTMLDivElement>();
  contextMenuFirstAction = $state<HTMLButtonElement>();
  deleteDialogElement = $state<HTMLDivElement | null>(null);

  readonly selectedSavedCommand = $derived(
    this.editor.id ? this.entries.find((entry) => entry.id === this.editor.id) ?? null : null
  );
  readonly structuralPending = $derived.by(() => this.queue.structuralPending);
  readonly saving = $derived.by(() => this.queue.saving);

  readonly queue: SettingsMutationQueue;
  readonly reorder: CommandReorderController;
  readonly history: CommandHistoryController;

  #disposed = false;
  #deleteTrigger: HTMLButtonElement | null = null;
  #resizePointerId: number | null = null;
  #resizeStartWidth = DEFAULT_LIST_WIDTH;
  #orderMigrationAttempted = false;
  #notificationVisibilityRevision = 0;
  #targetProcessing = false;

  constructor() {
    this.queue = new SettingsMutationQueue({
      save: async (snapshot) => cloneSettings(await saveQuickCommandsSettings(snapshot)),
      isDisposed: () => this.#disposed,
      applyAccepted: (accepted) => {
        this.entries = cloneEntries(accepted.entries);
        this.listWidth = accepted.listWidth;
        this.history.syncVisibleHistory();
      },
      rollbackTo: (snapshot, focusId) => {
        this.entries = cloneEntries(snapshot.entries);
        this.listWidth = snapshot.listWidth;
        this.history.syncVisibleHistory();
        this.focusEntry(focusId);
      }
    }, { orderVersion: QUICK_COMMAND_ORDER_VERSION, entries: [], history: [], listWidth: DEFAULT_LIST_WIDTH });

    this.reorder = new CommandReorderController({
      entries: () => this.entries,
      setEntries: (entries) => { this.entries = entries; },
      listElement: () => this.commandListElement,
      structuralBusy: () => this.structuralPending,
      currentSnapshot: () => this.currentSettingsSnapshot(),
      enqueue: (desired, rollback, focusId) => this.queue.enqueue(desired, rollback, focusId),
      focusEntry: (id) => this.focusEntry(id),
      selectCommand: (entry) => this.selectCommand(entry),
      setPanelError: (message) => { this.panelError = message; },
      isDisposed: () => this.#disposed
    });

    this.history = new CommandHistoryController({
      entries: () => this.entries,
      editorId: () => this.editor.id,
      setPanelError: (message) => { this.panelError = message; },
      clearFormErrors: () => { this.formErrors = []; },
      panelElement: () => this.panelElement,
      isDisposed: () => this.#disposed,
      followPaused: () => this.#targetProcessing,
      onRunStarted: (entry) => {
        this.selectCommand(entry);
        this.activeTab = 'previousRuns';
      }
    });
  }

  /** Load settings and history and attach listeners; returns the disposer. */
  mount(): () => void {
    this.#disposed = false;
    const entriesReady = this.refreshEntries();
    // Rust's run list follows the `quick-command-history` feed for as long as this panel lives (it keeps live runs
    // and has no open event; Rust notifies only on run state changes, so a hidden panel costs next to nothing).
    // The first frame is the current list: no pull, no poll timer.
    const historyFeed = stateFeed('quick-command-history');
    const stopHistory = historyFeed.onSnapshot((runs) => this.history.receiveFeed(runs));
    const releaseHistory = historyFeed.start();
    // A feed that ends (or errors) before it ever delivered is a failed first load: say so in the panel's error line.
    const stopWatchingHistory = $effect.root(() => {
      $effect(() => {
        if (historyFeed.value !== undefined) return;
        if (historyFeed.error === null && historyFeed.status !== 'error' && historyFeed.status !== 'closed') return;
        this.panelError = 'Run history is unavailable.';
      });
    });

    let targetWake = 0;
    const pullNotificationTarget = async () => {
      ++targetWake;
      if (this.#disposed || this.#targetProcessing) return;
      this.#targetProcessing = true;
      let wake: number;
      do {
        wake = targetWake;
        const visibilityRevision = this.#notificationVisibilityRevision;
        const isCurrent = () => !this.#disposed && visibilityRevision === this.#notificationVisibilityRevision;
        try {
          const target = await takeQuickCommandNotificationTarget();
          if (target) {
            await entriesReady;
            if (isCurrent()) await this.openNotificationTarget(target, isCurrent);
          }
        } catch {
          if (isCurrent()) this.panelError = 'Could not open the notified run. Find it in Previous runs.';
        }
      } while (!this.#disposed && wake !== targetWake);
      this.#targetProcessing = false;
      this.history.resumeFeed();
    };

    const unsubscribe = subscribeAll([
      // The first read runs after registration so an earlier wake cannot be lost.
      () => listenHere(IPC_EVENTS.commandPanelNotificationTarget, () => void pullNotificationTarget()).then(
        (unlisten) => { void pullNotificationTarget(); return unlisten; },
        (error: unknown) => { void pullNotificationTarget(); throw error; }
      ),
      () => listenHere<unknown>(IPC_EVENTS.quickCommandRunUpdated, (event) => {
        if (this.#disposed) return;
        this.history.handleRunUpdated(event.payload as QuickCommandRunUpdatedEvent);
      })
    ], (error) => {
      if (!this.#disposed) console.error('Failed to register command panel listener', error);
    });

    return () => {
      this.#disposed = true;
      this.reorder.dispose();
      this.history.dispose();
      stopWatchingHistory();
      stopHistory();
      releaseHistory();
      unsubscribe();
    };
  }

  // --- snapshots and persistence ---------------------------------------------------------------

  currentSettingsSnapshot(): SettingsSnapshot {
    return { orderVersion: QUICK_COMMAND_ORDER_VERSION, entries: cloneEntries(this.entries), history: [...this.history.allHistory], listWidth: this.listWidth };
  }

  focusEntry(id: string | null) {
    if (!id) return;
    void tick().then(() => {
      if (this.#disposed) return;
      this.commandListElement?.querySelector<HTMLButtonElement>(`[data-command-id="${CSS.escape(id)}"] .command-select`)?.focus();
    });
  }

  async refreshEntries() {
    if (this.#disposed) return;
    this.loading = true;
    this.panelError = '';
    try {
      const quickCommands = await loadQuickCommandsSettings();
      if (this.#disposed) return;
      const loaded = cloneSettings(quickCommands);
      this.queue.setBaseline(loaded);
      this.entries = cloneEntries(quickCommands.entries);
      this.history.allHistory = mergeQuickCommandRunHistoryEntries(this.history.allHistory, quickCommands.history);
      this.listWidth = quickCommands.listWidth;
      this.history.syncVisibleHistory();
      this.history.updatePendingFromHistory();
      if (this.editor.id && !this.entries.some((entry) => entry.id === this.editor.id)) this.editor = blankEditor();
      if (quickCommands.orderVersion === QUICK_COMMAND_ORDER_LEGACY && !this.#orderMigrationAttempted) {
        this.#orderMigrationAttempted = true;
        this.entries = sortQuickCommandsForLegacyMigration(this.entries);
        void this.queue.enqueue(this.currentSettingsSnapshot(), loaded, this.editor.id).catch((error) => {
          if (!this.#disposed) this.panelError = `Quick command order migration could not be saved: ${errorText(error)}`;
        });
      }
    } catch (error) {
      if (this.#disposed) return;
      this.panelError = 'Quick command settings are unavailable.';
      console.error('Failed to load quick commands', error);
    } finally {
      if (!this.#disposed) this.loading = false;
    }
  }

  // --- editor ----------------------------------------------------------------------------------

  updateEditor = (patch: Partial<CommandEditorModel>) => {
    this.editor = { ...this.editor, ...patch };
  };

  selectPaneTab = (tab: CommandPanelTab) => {
    this.reorder.cancelForAction();
    this.activeTab = tab;
    if (tab === 'previousRuns') void this.history.refresh();
  };

  startNewEntry = () => {
    this.reorder.cancelForAction();
    if (this.structuralPending) return;
    this.formErrors = [];
    this.panelError = '';
    this.activeTab = 'configuration';
    this.editor = blankEditor();
  };

  startEditEntry(entry: QuickCommandEntry) {
    this.reorder.cancelForAction();
    this.formErrors = [];
    this.panelError = '';
    this.activeTab = 'configuration';
    this.editor = editorForEntry(entry);
  }

  duplicateEntry(entry: QuickCommandEntry) {
    this.reorder.cancelForAction();
    if (this.structuralPending) return;
    this.formErrors = [];
    this.panelError = '';
    this.activeTab = 'configuration';
    this.editor = duplicateEditorFor(entry, this.entries.map((current) => current.label));
    this.contextEntry = null;
  }

  selectCommand = (entry: QuickCommandEntry) => {
    const preservePreviousRuns = this.activeTab === 'previousRuns';
    this.startEditEntry(entry);
    this.contextEntry = null;
    if (preservePreviousRuns) {
      this.activeTab = 'previousRuns';
      void this.history.refresh();
    }
  };

  saveEntry = async () => {
    if (this.#disposed) return;
    this.reorder.cancelForAction();
    if (this.saving) return;
    this.formErrors = validateEditor(this.editor);
    if (this.formErrors.length) return;
    const id = this.editor.id ?? nextUniqueQuickCommandId(this.editor.label, this.entries.map((entry) => entry.id));
    if (!id) { this.formErrors = ['Command id could not be derived from Label.']; return; }
    const editorBeforeSave = { ...this.editor };
    const nextEntry = entryFromEditor(this.editor, id);
    this.panelError = '';
    const rollback = this.currentSettingsSnapshot();
    const existingIndex = this.editor.id ? this.entries.findIndex((entry) => entry.id === this.editor.id) : -1;
    try {
      this.entries = existingIndex < 0
        ? [...this.entries, nextEntry]
        : this.entries.map((entry, index) => index === existingIndex ? nextEntry : entry);
      const saved = await this.queue.enqueue(this.currentSettingsSnapshot(), rollback, this.editor.id);
      if (this.#disposed) return;
      if (saved.entries.some((entry) => entry.id === id) && JSON.stringify(this.editor) === JSON.stringify(editorBeforeSave)) this.startEditEntry(nextEntry);
    } catch (error) {
      if (this.#disposed) return;
      this.formErrors = [errorText(error)];
    }
  };

  pickArtifactLocation = async () => {
    if (this.#disposed || this.artifactPickerBusy) return;
    this.artifactPickerBusy = true;
    this.formErrors = [];
    try {
      const selected = await pickQuickCommandArtifactLocation();
      if (!this.#disposed && selected !== null) this.updateEditor({ artifactLocation: selected });
    } catch (error) {
      if (!this.#disposed) this.formErrors = [errorText(error)];
    } finally {
      if (!this.#disposed) this.artifactPickerBusy = false;
    }
  };

  openSelectedArtifactLocation = async () => {
    if (!this.editor.id || !this.selectedSavedCommand?.artifactLocation || this.artifactOpenBusy || this.structuralPending) return;
    this.artifactOpenBusy = true;
    this.panelError = '';
    try {
      await openQuickCommandArtifactLocation(this.editor.id);
    } catch (error) {
      if (!this.#disposed) this.panelError = errorText(error);
    } finally {
      if (!this.#disposed) this.artifactOpenBusy = false;
    }
  };

  // --- delete confirmation ---------------------------------------------------------------------

  deleteEntry = async (id: string, event?: MouseEvent) => {
    if (this.#disposed) return;
    this.reorder.cancelForAction();
    if (this.structuralPending) return;
    const entry = this.entries.find((current) => current.id === id);
    if (!entry || this.deleteBusy) return;
    const trigger = event?.currentTarget;
    this.#deleteTrigger = trigger instanceof HTMLButtonElement ? trigger : null;
    this.deleteConfirmation = entry;
    this.contextEntry = null;
    await this.#focusDeleteConfirmation();
  };

  #deleteButtons(): HTMLButtonElement[] {
    return Array.from(this.deleteDialogElement?.querySelectorAll('button') ?? []) as HTMLButtonElement[];
  }

  async #focusDeleteConfirmation() {
    if (this.#disposed) return;
    await tick();
    if (this.#disposed || !this.deleteConfirmation || this.deleteBusy) return;
    this.#deleteButtons()[0]?.focus();
  }

  async #restoreDeleteTriggerFocus() {
    if (this.#disposed) return;
    const trigger = this.#deleteTrigger;
    this.#deleteTrigger = null;
    await tick();
    if (this.#disposed) return;
    if (trigger?.isConnected) trigger.focus();
    else this.panelElement?.focus();
  }

  #focusDeleteButton(direction: 1 | -1) {
    const buttons = this.#deleteButtons().filter((button) => !button.disabled);
    if (!buttons.length) { this.deleteDialogElement?.focus(); return; }
    const activeButton = document.activeElement instanceof HTMLButtonElement ? document.activeElement : null;
    const currentIndex = activeButton ? buttons.indexOf(activeButton) : -1;
    const nextIndex = currentIndex < 0 ? (direction > 0 ? 0 : buttons.length - 1) : (currentIndex + direction + buttons.length) % buttons.length;
    buttons[nextIndex]?.focus();
  }

  confirmDeleteEntry = async () => {
    if (this.#disposed) return;
    this.reorder.cancelForAction();
    if (!this.deleteConfirmation || this.deleteBusy || this.structuralPending) return;
    const id = this.deleteConfirmation.id;
    this.deleteBusy = true;
    this.formErrors = [];
    this.panelError = '';
    try {
      const latestRuns = await readQuickCommandHistory({ id });
      if (this.#disposed) return;
      if (latestRuns.some((run) => run.running)) { this.panelError = 'Cannot delete quick command while it is running.'; return; }
      const rollback = this.currentSettingsSnapshot();
      this.entries = this.entries.filter((entry) => entry.id !== id);
      await this.queue.enqueue(this.currentSettingsSnapshot(), rollback, id);
      if (this.#disposed) return;
      this.history.syncVisibleHistory();
      if (this.editor.id === id) this.editor = blankEditor();
      this.deleteConfirmation = null;
      await this.#restoreDeleteTriggerFocus();
    } catch (error) {
      if (this.#disposed) return;
      this.panelError = errorText(error);
      this.deleteConfirmation = null;
      await this.#restoreDeleteTriggerFocus();
    } finally {
      if (!this.#disposed) this.deleteBusy = false;
    }
  };

  cancelDeleteEntry = () => {
    if (this.deleteBusy) return;
    this.deleteConfirmation = null;
    void this.#restoreDeleteTriggerFocus();
  };

  handleDeleteConfirmationKeydown = (event: KeyboardEvent) => {
    if (event.key === 'Escape') { event.preventDefault(); this.cancelDeleteEntry(); return; }
    if (event.key !== 'Tab') return;
    event.preventDefault();
    if (this.deleteBusy) { this.deleteDialogElement?.focus(); return; }
    this.#focusDeleteButton(event.shiftKey ? -1 : 1);
  };

  // --- context menu ----------------------------------------------------------------------------

  #placeContextMenu(entry: QuickCommandEntry, x: number, y: number) {
    const panelBounds = this.panelElement!.getBoundingClientRect();
    this.contextMenuPosition = {
      x: Math.max(8, Math.min(x - panelBounds.left, panelBounds.width - CONTEXT_MENU_WIDTH)),
      y: Math.max(8, Math.min(y - panelBounds.top, panelBounds.height - CONTEXT_MENU_HEIGHT))
    };
    this.contextEntry = entry;
    void tick().then(() => this.contextMenuFirstAction?.focus());
  }

  openContextMenu = (event: MouseEvent, entry: QuickCommandEntry) => {
    event.preventDefault();
    this.reorder.cancelForAction();
    this.#placeContextMenu(entry, event.clientX, event.clientY);
  };

  openKeyboardContextMenu = (event: KeyboardEvent, entry: QuickCommandEntry) => {
    if (event.key !== 'ContextMenu' && !(event.key === 'F10' && event.shiftKey)) return;
    event.preventDefault();
    this.reorder.cancelForAction();
    const bounds = (event.currentTarget as HTMLElement).getBoundingClientRect();
    this.#placeContextMenu(entry, bounds.left, bounds.bottom);
  };

  commandRowKeydown = (event: KeyboardEvent, entry: QuickCommandEntry) => {
    if (this.reorder.handleReorderKeydown(event, entry)) return;
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      this.selectCommand(entry);
    } else {
      this.openKeyboardContextMenu(event, entry);
    }
  };

  showHistory = () => {
    if (!this.contextEntry) return;
    this.startEditEntry(this.contextEntry);
    this.activeTab = 'previousRuns';
    this.contextEntry = null;
    void this.history.refresh();
  };

  editContextEntry = () => {
    if (!this.contextEntry) return;
    this.startEditEntry(this.contextEntry);
    this.contextEntry = null;
  };

  duplicateContextEntry = () => {
    if (this.contextEntry) this.duplicateEntry(this.contextEntry);
  };

  dismissContextMenu = (event: MouseEvent) => {
    if (this.contextMenuElement?.contains(event.target as Node)) return;
    this.contextEntry = null;
  };

  dismissContextMenuOnEscape = (event: KeyboardEvent) => {
    if (event.key !== 'Escape') return;
    if (this.reorder.cancelActivePointerReorder()) { event.preventDefault(); return; }
    if (this.contextEntry) {
      event.preventDefault();
      const id = this.contextEntry.id;
      this.contextEntry = null;
      if (!this.entries.some((entry) => entry.id === id)) return;
      const owner = this.commandListElement?.querySelector<HTMLButtonElement>(`[data-command-id="${CSS.escape(id)}"] .command-select`);
      if (owner?.isConnected && !owner.disabled) owner.focus({ preventScroll: true });
    }
  };

  // --- list pane resize ------------------------------------------------------------------------

  get resizing(): boolean {
    return this.#resizePointerId !== null;
  }

  startListResize = (event: PointerEvent) => {
    if (this.structuralPending || this.reorder.hasPointerDrag) return;
    event.preventDefault();
    this.#resizeStartWidth = this.listWidth;
    this.#resizePointerId = event.pointerId;
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
  };

  resizeList = (event: PointerEvent) => {
    if (this.#resizePointerId !== event.pointerId || !this.panelElement) return;
    const panelLeft = this.panelElement.getBoundingClientRect().left;
    this.listWidth = Math.round(Math.min(Math.max(event.clientX - panelLeft - 16, LIST_WIDTH_MIN), LIST_WIDTH_MAX));
  };

  stopListResize = (event: PointerEvent) => {
    if (this.#resizePointerId !== event.pointerId) return;
    this.#resizePointerId = null;
    const rollback = { ...this.currentSettingsSnapshot(), listWidth: this.#resizeStartWidth };
    if (this.listWidth === this.#resizeStartWidth) return;
    void this.queue.enqueue(this.currentSettingsSnapshot(), rollback, this.editor.id).catch((error) => {
      if (!this.#disposed) this.panelError = `Quick command pane width could not be saved: ${errorText(error)}`;
    });
  };

  cancelListResize = (event: PointerEvent) => {
    if (this.#resizePointerId === event.pointerId) {
      this.listWidth = this.#resizeStartWidth;
      this.#resizePointerId = null;
    }
  };

  // --- window ----------------------------------------------------------------------------------

  closePanel = () => {
    ++this.#notificationVisibilityRevision;
    void hideCommandPanel().catch((error) => console.error('Failed to hide command panel', error));
  };

  handleVisibilityChange = () => {
    if (document.hidden) ++this.#notificationVisibilityRevision;
  };

  // --- notification deep link -------------------------------------------------------------------

  #notificationNavigationBlocked(): boolean {
    const history = this.history;
    return editorIsDirty(this.editor, this.entries) || this.saving || this.structuralPending || this.artifactPickerBusy
      || Boolean(this.deleteConfirmation || history.runningId || history.stoppingId || this.reorder.hasPointerDrag)
      || this.resizing || history.pendingBusy || history.pendingDraft !== '';
  }

  async openNotificationTarget(target: QuickCommandRunTarget, isCurrent: () => boolean) {
    const initialEditor = this.editor;
    const initialTab = this.activeTab;
    const matchesTarget = (run: QuickCommandRunHistoryEntry) => run.commandId === target.commandId && run.runId === target.runId;
    const preserveEdit = () => { this.panelError = 'Finish or cancel the current edit, then find the notified run in Previous runs.'; };
    // Search reveals a command without naming a run; there is no output to open.
    if (!target.runId) {
      const entry = this.entries.find((item) => item.id === target.commandId);
      if (!entry) this.panelError = 'That quick command is no longer available.';
      else if (this.#notificationNavigationBlocked()) {
        if (this.editor.id !== entry.id) this.panelError = `Finish or cancel the current edit, then select ${entry.label}.`;
      } else {
        this.startEditEntry(entry);
        this.contextEntry = null;
      }
      return;
    }
    if (this.#notificationNavigationBlocked()) { preserveEdit(); return; }

    let allRuns: QuickCommandRunHistoryEntry[];
    let historyRevision: number;
    do {
      historyRevision = this.history.readRevision;
      allRuns = await readQuickCommandHistory();
      if (!isCurrent()) return;
      if (this.editor !== initialEditor || this.activeTab !== initialTab || this.#notificationNavigationBlocked()) { preserveEdit(); return; }
      // Start a fresh authoritative read if another refresh was issued after ours.
    } while (historyRevision !== this.history.readRevision);
    const entry = this.entries.find((item) => item.id === target.commandId);
    const run = allRuns.find((item) => !item.running && matchesTarget(item));
    const snapshot = mergeQuickCommandRunHistoryEntries(this.history.allHistory, allRuns);
    if (!entry || !run || !snapshot.some(matchesTarget)) {
      this.panelError = 'The notified run is no longer available.';
      return;
    }

    this.startEditEntry(entry);
    this.contextEntry = null;
    this.activeTab = 'previousRuns';
    this.history.showNotifiedRun(snapshot, matchesTarget, run);
    await tick();
    if (!isCurrent() || this.editor.id !== target.commandId || this.activeTab !== 'previousRuns') return;
    const rowIndex = this.history.history.findIndex(matchesTarget);
    if (rowIndex !== -1) {
      this.panelElement?.querySelectorAll<HTMLElement>('.command-history-run')[rowIndex]?.scrollIntoView?.({ block: 'nearest', behavior: 'instant' });
    }
  }
}
