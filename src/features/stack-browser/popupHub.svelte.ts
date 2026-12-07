import { untrack } from 'svelte';
import { IPC_EVENTS, type StackFileOperationProgress } from '../../ipc/events.js';
import { subscribeAll } from '../../ipc/subscriptions';
import { STACK_POPUP_CLOSE_REQUESTED_EVENT } from '../../lib/stackPopup';
import { ContextMenuController } from './contextMenuController.svelte';
import { DragController } from './dragController.svelte';
import { EntryActionsController } from './entryActionsController.svelte';
import { EntryEditController } from './entryEditController.svelte';
import { ExitGuardController } from './exitGuardController.svelte';
import { FileOperationsController } from './fileOperationsController.svelte';
import { FolderWatchController } from './folderWatchController.svelte';
import { StackGitController } from './gitController.svelte';
import { StackIconHydration } from './iconHydration.svelte';
import { LazyPanesController } from './lazyPanesController.svelte';
import { ListingController } from './listingController.svelte';
import { PathEditController } from './pathEditController.svelte';
import { StackPopupCore } from './popupCore.svelte';
import { ResizeController } from './resizeController.svelte';
import { RoutingController } from './routingController.svelte';
import { SelectionController } from './selectionController.svelte';
import { ShortcutsController } from './shortcutsController.svelte';
import { SpreadController } from './spreadController.svelte';
import { defaultStackBrowserApi, type StackBrowserApi } from './stackBrowserApi';
import { ViewportController } from './viewportController.svelte';

export type StackPopupControllers = {
  icons: StackIconHydration;
  git: StackGitController;
  watch: FolderWatchController;
  listing: ListingController;
  viewport: ViewportController;
  routing: RoutingController;
  path: PathEditController;
  exit: ExitGuardController;
  selection: SelectionController;
  drag: DragController;
  ops: FileOperationsController;
  entryEdit: EntryEditController;
  entryActions: EntryActionsController;
  menus: ContextMenuController;
  panes: LazyPanesController;
  resize: ResizeController;
  shortcuts: ShortcutsController;
  spread: SpreadController;
};

export type StackPopup = StackPopupControllers & {
  core: StackPopupCore;
  /** Begin listening and delivering; returns the teardown the surface runs on unmount. */
  start(): () => void;
  /** Reactive reconciliations; call once from the surface's component initialisation. */
  installEffects(): void;
};

/** Composition root: builds the shared core and every controller, wires them, and owns start/stop. */
export function createStackPopup(api: StackBrowserApi = defaultStackBrowserApi): StackPopup {
  const core = new StackPopupCore();
  const controllers: StackPopupControllers = {
    icons: new StackIconHydration(core, api),
    git: new StackGitController(core, api),
    watch: new FolderWatchController(core, api),
    listing: new ListingController(core, api),
    viewport: new ViewportController(core),
    routing: new RoutingController(core, api),
    path: new PathEditController(core, api),
    exit: new ExitGuardController(core, api),
    selection: new SelectionController(core),
    drag: new DragController(core, api),
    ops: new FileOperationsController(core, api),
    entryEdit: new EntryEditController(core, api),
    entryActions: new EntryActionsController(core, api),
    menus: new ContextMenuController(core, api),
    panes: new LazyPanesController(core),
    resize: new ResizeController(core, api),
    shortcuts: new ShortcutsController(core),
    spread: new SpreadController(core)
  };
  core.c = controllers;

  function start(): () => void {
    const unlisteners: Array<() => void> = [];
    const watchStarted = controllers.watch.startDelivery(unlisteners, () => core.disposed);
    const stopListening = subscribeAll([
      // Registered in this synchronous batch (not chained after the watch): the lazy window reports
      // ready only after every listener of the batch is live.
      () => controllers.routing.listenForOpenRequests(watchStarted),
      () => api.listen(STACK_POPUP_CLOSE_REQUESTED_EVENT, () => controllers.exit.closePopup()),
      () => api.listen<StackFileOperationProgress>(IPC_EVENTS.stackFileOperationProgress, ({ payload }) => controllers.ops.handleProgress(payload)),
      () => api.currentWindow().onDragDropEvent((event) => {
        if (event.payload.type === 'drop') controllers.drag.handleNativeDrop(event.payload);
      })
    ], (error) => console.error('Failed to register a Stack popup window listener', error));

    return () => {
      core.disposed = true;
      controllers.drag.cancel();
      controllers.git.dispose();
      controllers.watch.suspend();
      controllers.menus.dispose();
      core.folderLoadSequence += 1;
      controllers.icons.dispose();
      controllers.selection.dispose();
      controllers.path.dispose();
      controllers.resize.dispose();
      controllers.ops.dispose();
      stopListening();
      for (const unlisten of unlisteners) unlisten();
    };
  }

  function installEffects(): void {
    // A modal, menu, draft or load makes a row drag illegitimate; abandon any gesture the moment one appears.
    $effect.pre(() => {
      if (core.dragBlocked) untrack(() => controllers.drag.cancel());
    });
    // The path field follows the current folder unless the user is mid-edit.
    $effect.pre(() => {
      controllers.path.syncWhenIdle();
    });
  }

  return { ...controllers, core, start, installEffects };
}
