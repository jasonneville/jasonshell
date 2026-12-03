import { flushSync, tick } from 'svelte';
import { IPC_EVENTS } from '../../ipc/events.js';
import { listenHere, subscribeAll } from '../../ipc/subscriptions';
import { hideCommandPanel } from '../../lib/commandPanel';
import {
  QUICK_COMMAND_ORDER_LEGACY,
  QUICK_COMMAND_ORDER_VERSION,
  loadQuickCommandsSettings,
  mergeQuickCommandRunHistoryEntries,
  nextUniqueQuickCommandId,
  saveQuickCommandsSettings,
  sortQuickCommandsForLegacyMigration,
  type QuickCommandEntry,
  type QuickCommandRunUpdatedEvent
} from '../../lib/quickCommands';
import { stateFeed } from '../../lib/stateFeed.svelte';
import {
  DEFAULT_LIST_WIDTH,
  blankEditor,
  cloneEntries,
  cloneSettings,
  duplicateEditorFor,
  editorForEntry,
  editorIsDirty,
  entryFromEditor,
  type CommandEditorModel,
  type SettingsSnapshot
} from './commandEditor';
import { CommandRunFormController, type RunFormOrigin } from './commandRunFormController.svelte';
import { InputsEditorController } from './inputsEditorController.svelte';
import { CommandArtifactController } from './commandArtifactController.svelte';
import { CommandContextMenuController } from './commandContextMenuController.svelte';
import { CommandDeleteController } from './commandDeleteController.svelte';
import { CommandListResizeController } from './commandListResizeController.svelte';
import { CommandNotificationTargetController } from './commandNotificationTargetController.svelte';
import { CommandHistoryController } from './commandHistoryController.svelte';
import { CommandReorderController } from './commandReorderController.svelte';
import { SettingsMutationQueue } from './settingsMutationQueue.svelte';

export type CommandPanelTab = 'output' | 'history' | 'edit';

/** A navigation held back by the unsaved-changes dialog: what runs after Discard or a successful Save. */
export type NavigationRequest = { proceed: () => void };

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/**
 * State and behaviour of the Quick Commands panel: the saved-command list and editor, settings saves, inline rename,
 * navigation with the unsaved-changes dialog and panel keys. Run history, ordering, the run form, declared inputs,
 * the context menu, delete confirmation, pane resize, artifact folders and notification deep links are delegated to
 * their own controllers.
 */
export class CommandPanelController {
  entries = $state.raw<QuickCommandEntry[]>([]);
  loading = $state(true);
  panelError = $state('');
  formErrors = $state<string[]>([]);
  editor = $state.raw<CommandEditorModel>(blankEditor());
  activeTab = $state<CommandPanelTab>('output');
  /** An unsaved new command is open: the list shows its "Untitled command" row. */
  creatingNew = $state(false);
  renamingId = $state<string | null>(null);
  renameDraft = $state('');
  navigationRequest = $state.raw<NavigationRequest | null>(null);
  /** "Save and switch" is waiting for its save: the dialog stays open and inert until it resolves. */
  navigationBusy = $state(false);
  /** Text of the panel's single polite live region ("Saved", "Run started", ...). */
  announcement = $state('');
  listWidth = $state(DEFAULT_LIST_WIDTH);
  /** The rename box sits beside the narrow Select (opened from More actions) instead of in the row. */
  renameInPicker = $state(false);

  // Elements bound by the views.
  panelElement = $state<HTMLDivElement>();
  commandListElement = $state<HTMLUListElement | null>(null);
  unsavedDialogElement = $state<HTMLDivElement | null>(null);
  labelInputElement = $state<HTMLInputElement | null>(null);

  readonly selectedSavedCommand = $derived(
    this.editor.id ? this.entries.find((entry) => entry.id === this.editor.id) ?? null : null
  );
  readonly structuralPending = $derived.by(() => this.queue.structuralPending);
  readonly saving = $derived.by(() => this.queue.saving);
  /** An editor save is in flight (other queued saves, such as a rename or reorder, do not block one). */
  editorSaving = $state(false);
  readonly editorDirty = $derived(editorIsDirty(this.editor, this.entries));
  /** The editor holds a saved command or a new draft (the Edit tab has something to show). */
  readonly editorOpen = $derived(Boolean(this.editor.id) || this.creatingNew);

  readonly queue: SettingsMutationQueue;
  readonly reorder: CommandReorderController;
  readonly history: CommandHistoryController;
  readonly runForm: CommandRunFormController;
  /** The Edit tab's declared inputs and validation summary. */
  readonly inputs: InputsEditorController;
  readonly menu: CommandContextMenuController;
  readonly deletion: CommandDeleteController;
  readonly targets: CommandNotificationTargetController;
  readonly resize: CommandListResizeController;
  readonly artifacts: CommandArtifactController;

  #disposed = false;
  #orderMigrationAttempted = false;
  #dialogReturnFocus: HTMLElement | null = null;
  #lastEditorFocus: HTMLElement | null = null;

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
      followPaused: () => this.targets.processing,
      onRunStarted: (entry) => {
        // Never throw away a draft for another command; otherwise follow the run on Output (History, which also
        // shows the live run expanded, stays where it is).
        if (this.editorDirty && this.editor.id !== entry.id) return;
        if (this.editor.id !== entry.id || this.creatingNew) this.#select(entry);
        if (this.activeTab !== 'history') this.activeTab = 'output';
        this.announce('Run started');
      }
    });

    this.menu = new CommandContextMenuController({
      panelElement: () => this.panelElement,
      listElement: () => this.commandListElement,
      entries: () => this.entries,
      moreTarget: () => (this.creatingNew ? null : this.selectedSavedCommand),
      cancelForAction: () => this.reorder.cancelForAction(),
      cancelActivePointerReorder: () => this.reorder.cancelActivePointerReorder(),
      startRename: (entry, inPicker) => this.startRename(entry, inPicker),
      requestDelete: (id, returnFocusTo) => void this.deletion.deleteEntry(id, undefined, returnFocusTo),
      showHistory: (entry) => this.requestNavigation(() => {
        const switching = entry.id !== this.editor.id || this.creatingNew;
        this.activeTab = 'history';
        // Selecting on History refreshes once; staying on the same command refreshes here instead.
        if (switching) this.#select(entry);
        else void this.history.refresh();
      }),
      edit: (entry) => (entry.id === this.editor.id && !this.creatingNew ? this.openEditor() : this.startEditEntry(entry)),
      duplicate: (entry) => this.duplicateEntry(entry)
    });

    this.deletion = new CommandDeleteController({
      isDisposed: () => this.#disposed,
      entries: () => this.entries,
      cancelForAction: () => this.reorder.cancelForAction(),
      structuralPending: () => this.structuralPending,
      closeMenu: () => this.menu.close(),
      panelElement: () => this.panelElement,
      removeEntry: async (id) => {
        const rollback = this.currentSettingsSnapshot();
        this.entries = this.entries.filter((entry) => entry.id !== id);
        await this.queue.enqueue(this.currentSettingsSnapshot(), rollback, id);
        if (this.#disposed) return;
        this.history.syncVisibleHistory();
        if (this.editor.id === id) this.editor = blankEditor();
      },
      setPanelError: (message) => { this.panelError = message; },
      clearFormErrors: () => { this.formErrors = []; }
    });

    this.targets = new CommandNotificationTargetController({
      isDisposed: () => this.#disposed,
      entries: () => this.entries,
      editor: () => this.editor,
      activeTab: () => this.activeTab,
      select: (entry) => this.#select(entry),
      showTab: (tab) => { this.activeTab = tab; },
      setPanelError: (message) => { this.panelError = message; },
      navigationBlocked: () => this.#notificationNavigationBlocked(),
      openForm: (entry) => void this.runForm.open(entry, 'notification'),
      panelElement: () => this.panelElement,
      history: this.history
    });

    this.resize = new CommandListResizeController({
      width: () => this.listWidth,
      setWidth: (width) => { this.listWidth = width; },
      panelElement: () => this.panelElement,
      blocked: () => this.structuralPending || this.reorder.hasPointerDrag,
      save: (previous) => {
        const rollback = { ...this.currentSettingsSnapshot(), listWidth: previous };
        void this.queue.enqueue(this.currentSettingsSnapshot(), rollback, this.editor.id).catch((error) => {
          if (!this.#disposed) this.panelError = `Quick command pane width could not be saved: ${errorText(error)}`;
        });
      }
    });

    this.artifacts = new CommandArtifactController({
      isDisposed: () => this.#disposed,
      selected: () => this.selectedSavedCommand,
      structuralPending: () => this.structuralPending,
      setArtifactLocation: (path) => this.updateEditor({ artifactLocation: path }),
      setFormErrors: (errors) => { this.formErrors = errors; },
      setPanelError: (message) => { this.panelError = message; }
    });

    this.inputs = new InputsEditorController({
      editor: () => this.editor,
      updateEditor: (patch) => this.updateEditor(patch),
      announce: (message) => this.announce(message),
      panelElement: () => this.panelElement,
      entries: () => this.entries,
      pendingRequest: () => this.history.pendingRequest,
      isEditing: (id) => this.editor.id === id && !this.creatingNew,
      requestNavigation: (proceed) => this.requestNavigation(proceed),
      select: (entry) => this.#select(entry),
      showEditTab: () => { this.menu.close(); this.activeTab = 'edit'; }
    });

    this.runForm = new CommandRunFormController({
      isDisposed: () => this.#disposed,
      onOpened: (entry) => {
        // The memory read was async: a draft for another command typed meanwhile wins, and the form does not open.
        const switching = this.editor.id !== entry.id || this.creatingNew;
        if (switching && this.editorDirty) {
          this.announce('Finish or cancel the current edit first');
          return false;
        }
        if (switching) this.#select(entry);
        this.menu.close();
        this.activeTab = 'output';
        this.announce(`Form opened: Run ${entry.label}`);
        return true;
      },
      run: (entry, inputs) => this.history.runEntry(entry, inputs, { reportError: false }),
      onCancelled: (entry, origin, invoker) => {
        if (origin === 'editor' && this.editor.id === entry.id) {
          this.activeTab = 'edit';
          flushSync();
          this.panelElement?.querySelector<HTMLButtonElement>('.command-save-run-button')?.focus();
          return;
        }
        // Back to whatever opened the form (a Run button, the row); the row when that control is gone.
        flushSync();
        if (invoker?.isConnected && this.panelElement?.contains(invoker) && !invoker.closest('[inert]')) invoker.focus();
        else this.#returnFocusToRow(entry.id);
      },
      onSubmitted: (entry) => {
        // Run moves focus to the terminal (the row when there is no transcript yet).
        void tick().then(() => {
          if (this.#disposed) return;
          const shell = this.panelElement?.querySelector<HTMLElement>('#command-panel-output .command-transcript-shell');
          if (shell) shell.focus();
          else this.#returnFocusToRow(entry.id);
        });
      }
    });
  }

  /** Run `entry`: straight away when it declares no inputs, otherwise through the run form. */
  requestRun = (entry: QuickCommandEntry, origin: RunFormOrigin = 'row', options: { useLastSubmitted?: boolean } = {}) => {
    this.reorder.cancelForAction();
    if (!entry.inputs?.length) { void this.history.runEntry(entry); return; }
    const invoker = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const open = () => void this.runForm.open(entry, origin, { ...options, invoker });
    // Never throw away another command's draft to show this one's form.
    if (this.editor.id === entry.id && !this.creatingNew) open();
    else this.requestNavigation(open);
  };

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

    const unsubscribe = subscribeAll([
      // The first read runs after registration so an earlier wake cannot be lost.
      () => listenHere(IPC_EVENTS.commandPanelNotificationTarget, () => void this.targets.pull(entriesReady)).then(
        (unlisten) => { void this.targets.pull(entriesReady); return unlisten; },
        (error: unknown) => { void this.targets.pull(entriesReady); throw error; }
      ),
      () => listenHere<unknown>(IPC_EVENTS.quickCommandRunUpdated, (event) => {
        if (this.#disposed) return;
        this.history.handleRunUpdated(event.payload as QuickCommandRunUpdatedEvent);
      })
    ], (error) => {
      if (!this.#disposed) console.error('Failed to register command panel listener', error);
    });

    // Crossing the 400px breakpoint can hide an open rename box (row list vs Select); end it instead of stranding focus.
    const panelElement = this.panelElement;
    const layoutObserver = typeof ResizeObserver === 'undefined' || !panelElement ? null : new ResizeObserver(() => this.syncRenameVisibility());
    if (panelElement) layoutObserver?.observe(panelElement);

    return () => {
      this.#disposed = true;
      layoutObserver?.disconnect();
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

  /** Announce through the single polite live region; the same text twice is announced twice. */
  announce(message: string) {
    this.reorder.liveMessage = '';
    this.announcement = '';
    void tick().then(() => { if (!this.#disposed) this.announcement = message; });
  }

  selectPaneTab = (tab: CommandPanelTab) => {
    this.reorder.cancelForAction();
    this.activeTab = tab;
    if (tab === 'history') void this.history.refresh();
  };

  /** Run `proceed` now when the editor is clean; otherwise ask first with the unsaved-changes dialog. */
  requestNavigation = (proceed: () => void) => {
    if (!this.editorDirty) { proceed(); return; }
    const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    this.#dialogReturnFocus = active?.closest('#command-panel-edit') ? active : this.#lastEditorFocus;
    this.navigationRequest = { proceed };
    void tick().then(() => {
      if (this.#disposed || !this.navigationRequest) return;
      this.unsavedDialogElement?.querySelector<HTMLButtonElement>('button')?.focus();
    });
  };

  keepEditing = () => {
    if (!this.navigationRequest || this.navigationBusy) return;
    this.navigationRequest = null;
    this.activeTab = 'edit';
    this.#focusEditorField(this.#dialogReturnFocus);
  };

  discardAndContinue = () => {
    const request = this.navigationRequest;
    if (!request || this.navigationBusy) return;
    this.navigationRequest = null;
    this.#discardDraft();
    request.proceed();
  };

  /** Save, then switch. The dialog stays open (busy) until the save resolves; edits typed meanwhile cancel the switch. */
  saveAndContinue = async () => {
    const request = this.navigationRequest;
    if (!request || this.navigationBusy) return;
    this.navigationBusy = true;
    let saved = false;
    try {
      saved = await this.saveEntry();
    } finally {
      this.navigationBusy = false;
      this.navigationRequest = null;
    }
    if (this.#disposed) return;
    if (saved) { request.proceed(); return; }
    this.activeTab = 'edit';
    this.#focusEditorField(this.#dialogReturnFocus);
  };

  handleUnsavedDialogKeydown = (event: KeyboardEvent) => {
    if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); this.keepEditing(); return; }
    if (event.key !== 'Tab') return;
    event.preventDefault();
    event.stopPropagation();
    // While busy the buttons are aria-disabled, not disabled, so focus never falls out of the dialog.
    const buttons = Array.from(this.unsavedDialogElement?.querySelectorAll<HTMLButtonElement>('button') ?? []);
    if (!buttons.length) return;
    const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
    const step = event.shiftKey ? -1 : 1;
    buttons[index < 0 ? 0 : (index + step + buttons.length) % buttons.length]?.focus();
  };

  trackEditorFocus = (event: FocusEvent) => {
    if (event.target instanceof HTMLElement) this.#lastEditorFocus = event.target;
  };

  #focusEditorField(target: HTMLElement | null) {
    void tick().then(() => {
      if (this.#disposed) return;
      if (target?.isConnected) target.focus();
      else this.labelInputElement?.focus();
    });
  }

  /** Drop unsaved edits: a new draft disappears, a saved command reverts to what is saved. */
  /** Errors, the validation summary and input Undo belong to one draft; a new or discarded draft drops them. */
  #resetDraftUi() {
    this.formErrors = [];
    this.inputs.reset();
  }

  #discardDraft() {
    this.#resetDraftUi();
    if (this.creatingNew || !this.editor.id) {
      this.creatingNew = false;
      this.editor = blankEditor();
      return;
    }
    const saved = this.entries.find((entry) => entry.id === this.editor.id);
    this.editor = saved ? editorForEntry(saved) : blankEditor();
  }

  /** Make `entry` the selected command without changing tab. */
  #select(entry: QuickCommandEntry) {
    this.reorder.cancelForAction();
    if (this.runForm.current && this.runForm.current.entry.id !== entry.id) this.runForm.dismiss();
    this.#resetDraftUi();
    this.panelError = '';
    this.creatingNew = false;
    this.menu.close();
    this.editor = editorForEntry(entry);
    this.history.syncVisibleHistory();
    if (this.activeTab === 'history') void this.history.refresh();
  }

  #returnFocusToRow(id: string | null) {
    void tick().then(() => {
      if (this.#disposed) return;
      const row = id ? this.commandListElement?.querySelector<HTMLButtonElement>(`[data-command-id="${CSS.escape(id)}"] .command-select`) : null;
      // Under 400px the row list is replaced by the command Select.
      const picker = this.panelElement?.querySelector<HTMLSelectElement>('.command-list-picker select');
      const pickerShown = Boolean(picker?.getClientRects().length);
      if (row && (!pickerShown || row.getClientRects().length)) row.focus();
      else if (picker && pickerShown) picker.focus();
      else this.panelElement?.focus();
    });
  }

  #focusLabel() {
    void tick().then(() => { if (!this.#disposed) this.labelInputElement?.focus(); });
  }

  /** Ctrl+E: show the editor in place of Output, focus in Label. */
  openEditor = () => {
    this.reorder.cancelForAction();
    if (!this.editorOpen) { this.startNewEntry(); return; }
    this.menu.close();
    this.activeTab = 'edit';
    this.#focusLabel();
  };

  /** Failure banner "Edit command": the editor with focus in Commands (Arguments in direct mode). */
  editCommandLines = () => {
    if (!this.editorOpen) return;
    this.reorder.cancelForAction();
    this.menu.close();
    this.activeTab = 'edit';
    void tick().then(() => { if (!this.#disposed) this.panelElement?.querySelector<HTMLTextAreaElement>('#command-edit-lines')?.focus(); });
  };

  /** Leave the editor (Esc, Cancel, Discard): back to Output with focus on the command's row. */
  closeEditor = () => {
    const wasNew = this.creatingNew || !this.editor.id;
    this.#discardDraft();
    this.activeTab = 'output';
    if (wasNew) void tick().then(() => this.panelElement?.querySelector<HTMLButtonElement>('.command-create-button')?.focus());
    else this.#returnFocusToRow(this.editor.id);
  };

  cancelEditing = () => {
    this.requestNavigation(this.closeEditor);
  };

  startNewEntry = () => {
    this.reorder.cancelForAction();
    if (this.structuralPending) return;
    this.requestNavigation(() => {
      this.#resetDraftUi();
      this.panelError = '';
      this.menu.close();
      this.editor = blankEditor();
      this.creatingNew = true;
      this.activeTab = 'edit';
      this.#focusLabel();
    });
  };

  startEditEntry(entry: QuickCommandEntry) {
    this.requestNavigation(() => {
      this.#select(entry);
      this.activeTab = 'edit';
      this.#focusLabel();
    });
  }

  duplicateEntry(entry: QuickCommandEntry) {
    this.reorder.cancelForAction();
    if (this.structuralPending) return;
    this.menu.close();
    this.requestNavigation(() => {
      this.#resetDraftUi();
      this.panelError = '';
      this.editor = duplicateEditorFor(entry, this.entries.map((current) => current.label));
      this.creatingNew = true;
      this.activeTab = 'edit';
      this.#focusLabel();
    });
  }

  /** Row click, Space or the narrow Select: select the command, keeping the current tab. */
  selectCommand = (entry: QuickCommandEntry) => {
    this.menu.close();
    if (entry.id === this.editor.id && !this.creatingNew) return;
    this.requestNavigation(() => this.#select(entry));
  };

  /**
   * Validate, save the editor, then optionally run the saved command. Resolves true only when the save landed and the
   * editor still holds exactly what was saved (edits typed during the save keep the editor dirty and resolve false).
   */
  saveEntry = async ({ andRun = false }: { andRun?: boolean } = {}): Promise<boolean> => {
    if (this.#disposed) return false;
    this.reorder.cancelForAction();
    if (this.editorSaving) return false;
    this.formErrors = [];
    // The summary at the top lists every problem and takes focus; the fields point at their own messages.
    if (this.inputs.refuseSave()) return false;
    const id = this.editor.id ?? nextUniqueQuickCommandId(this.editor.label, this.entries.map((entry) => entry.id));
    if (!id) { this.formErrors = ['Command id could not be derived from Label.']; return false; }
    const editorBeforeSave = { ...this.editor };
    const nextEntry = entryFromEditor(this.editor, id);
    this.panelError = '';
    const rollback = this.currentSettingsSnapshot();
    const existingIndex = this.editor.id ? this.entries.findIndex((entry) => entry.id === this.editor.id) : -1;
    this.editorSaving = true;
    try {
      this.entries = existingIndex < 0
        ? [...this.entries, nextEntry]
        : this.entries.map((entry, index) => index === existingIndex ? nextEntry : entry);
      const saved = await this.queue.enqueue(this.currentSettingsSnapshot(), rollback, this.editor.id);
      if (this.#disposed || !saved.entries.some((entry) => entry.id === id)) return false;
      this.announce('Saved');
      if (JSON.stringify(this.editor) !== JSON.stringify(editorBeforeSave)) return false;
      this.creatingNew = false;
      this.inputs.reset();
      this.editor = editorForEntry(nextEntry, this.editor.inputs);
      // A command with declared inputs asks for them first: the form opens over Output instead of running.
      if (andRun && nextEntry.inputs?.length) this.requestRun(nextEntry, 'editor');
      else if (andRun) await this.history.runEntry(nextEntry);
      return true;
    } catch (error) {
      if (this.#disposed) return false;
      this.formErrors = [errorText(error)];
      return false;
    } finally {
      this.editorSaving = false;
    }
  };

  // --- inline rename (F2) ----------------------------------------------------------------------

  startRename(entry: QuickCommandEntry, inPicker = false) {
    this.reorder.cancelForAction();
    if (this.structuralPending) return;
    this.menu.close();
    this.renameInPicker = inPicker;
    this.renamingId = entry.id;
    this.renameDraft = entry.label;
    void tick().then(() => {
      const box = this.panelElement?.querySelector<HTMLInputElement>('.command-rename-input');
      box?.focus();
      box?.select();
    });
  }

  #endRename() {
    this.renamingId = null;
    this.renameInPicker = false;
  }

  cancelRename = () => {
    const id = this.renamingId;
    if (!id) return;
    this.#endRename();
    this.#returnFocusToRow(id);
  };

  /** A rename box that layout has hidden (the panel crossed 400px) is cancelled rather than left focused off-screen. */
  syncRenameVisibility = () => {
    if (!this.renamingId) return;
    const box = this.panelElement?.querySelector<HTMLInputElement>('.command-rename-input');
    if (box && !box.getClientRects().length && this.panelElement?.getClientRects().length) this.cancelRename();
  };

  /** Save a label-only change. Empty keeps the box open; an unchanged label just closes it. */
  commitRename = async () => {
    const id = this.renamingId;
    const entry = id ? this.entries.find((item) => item.id === id) : undefined;
    if (!id || !entry) { this.#endRename(); return; }
    const label = this.renameDraft.trim();
    if (!label) return;
    this.#endRename();
    if (label === entry.label || this.structuralPending) { this.#returnFocusToRow(id); return; }
    // The open editor follows the rename when its Label still shows the saved label, even if other fields are dirty.
    const editorFollows = this.editor.id === id && !this.creatingNew && this.editor.label === entry.label;
    const rollback = this.currentSettingsSnapshot();
    this.entries = this.entries.map((item) => item.id === id ? { ...item, label } : item);
    if (editorFollows) this.editor = { ...this.editor, label };
    this.panelError = '';
    try {
      await this.queue.enqueue(this.currentSettingsSnapshot(), rollback, id);
      if (this.#disposed) return;
      this.announce(`Renamed to ${label}`);
      this.#returnFocusToRow(id);
    } catch (error) {
      if (this.#disposed) return;
      const restored = this.entries.find((item) => item.id === id);
      if (editorFollows && restored && this.editor.id === id && this.editor.label === label) this.editor = { ...this.editor, label: restored.label };
      this.panelError = `Rename failed: ${errorText(error)}`;
    }
  };

  handleRenameKeydown = (event: KeyboardEvent) => {
    if (event.key === 'Enter') { event.preventDefault(); event.stopPropagation(); void this.commitRename(); }
    else if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); this.cancelRename(); }
  };

  handleRenameBlur = () => {
    if (!this.renamingId) return;
    if (this.renameDraft.trim()) void this.commitRename();
    else this.cancelRename();
  };

  /** Row keys: Enter runs, Space selects, F2 renames; Alt+Arrow reorders; Ctrl/Meta chords reach the panel. */
  commandRowKeydown = (event: KeyboardEvent, entry: QuickCommandEntry) => {
    if (this.reorder.handleReorderKeydown(event, entry)) return;
    const chord = event.ctrlKey || event.metaKey || event.altKey;
    if (event.key === 'F2' && !chord) {
      event.preventDefault();
      this.startRename(entry);
    } else if (event.key === 'Enter' && !chord) {
      event.preventDefault();
      // Concurrent runs are allowed; Enter only refuses while a launch is in flight or this command already runs.
      if (this.history.activeCommandIds.has(entry.id)) this.announce(`${entry.label} is already running`);
      else if (this.history.runningId) this.announce('Another command is running');
      else this.requestRun(entry);
    } else if (event.key === ' ' && !chord) {
      event.preventDefault();
      this.selectCommand(entry);
    } else {
      this.menu.openKeyboardContextMenu(event, entry);
    }
  };

  // --- window ----------------------------------------------------------------------------------

  /**
   * Panel keys. Inner layers (rename box, delete confirmation, unsaved dialog, input prompt, menus) consume their own
   * keys first; this sees what is left: Ctrl/Meta+E, Ctrl+S, Ctrl+Enter, then Escape (editor, else close).
   */
  handleKeydown = (event: KeyboardEvent) => {
    if (event.key === 'Escape' && this.menu.dismissOnEscape(event)) return;
    if (event.defaultPrevented || this.deletion.deleteConfirmation || this.navigationRequest || this.renamingId) return;
    const mod = (event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey;
    const key = event.key.toLowerCase();
    // The run form is modal: its own keys work even before focus has moved into it, and nothing else does.
    if (this.runForm.current) {
      if (event.key === 'Escape' || (mod && key === 'enter')) this.runForm.handleKeydown(event);
      return;
    }
    if ((event.ctrlKey || event.metaKey) && event.shiftKey && !event.altKey && key === 'i') {
      if (this.history.focusPendingField()) event.preventDefault();
      return;
    }
    if (mod && key === 'e') { event.preventDefault(); this.openEditor(); return; }
    if (mod && (key === 's' || key === 'enter') && this.activeTab === 'edit' && this.editorOpen) {
      event.preventDefault();
      void this.saveEntry({ andRun: key === 'enter' });
      return;
    }
    if (event.key === 'Escape') this.#handleEscape(event);
  };

  #handleEscape(event: KeyboardEvent) {
    event.preventDefault();
    event.stopPropagation();
    if (this.activeTab === 'edit' && this.editorOpen) this.requestNavigation(this.closeEditor);
    else this.closePanel();
  }

  closePanel = () => {
    this.targets.invalidate();
    void hideCommandPanel().catch((error) => console.error('Failed to hide command panel', error));
  };

  handleVisibilityChange = () => {
    if (!document.hidden) return;
    this.targets.invalidate();
    // A hidden panel keeps no typed secret: the run form drops its secrets (text values stay) and the prompt re-masks.
    this.runForm.clearSecrets();
    this.history.clearRevealedSecret();
  };

  /** A notification deep link never throws away work in progress. */
  #notificationNavigationBlocked(): boolean {
    const history = this.history;
    return editorIsDirty(this.editor, this.entries) || this.saving || this.structuralPending || this.artifacts.pickerBusy
      || Boolean(this.deletion.deleteConfirmation || history.runningId || history.stoppingId || this.reorder.hasPointerDrag)
      || this.resize.active || history.pendingBusy || history.pendingDraft !== '' || this.navigationRequest !== null
      || this.runForm.current !== null;
  }
}
