// Every event the top bar listens to, in one place. Listeners are window-scoped (listenHere) and
// registered through subscribeAll so a late registration after unmount is released immediately.
import { EVENTS } from '../../ipc/events.js';
import type { SearchActionRequest, SearchPrefillRequest, StackOpenPathRequest, ThemeSelectRequest } from '../../ipc/bindings.js';
import { requestShellThemeSelection } from '../../lib/themes';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { IPC_EVENTS } from '../../ipc/events.js';
import { listenHere, type ListenerRegistration } from '../../ipc/subscriptions';
import { CONTEXT_MENU_OVERLAY_SELECT_EVENT, type ContextMenuOverlaySelection } from '../../lib/contextMenuOverlay';
import {
  SEARCH_ENGINE_PROGRESS_EVENT,
  SEARCH_INDEX_REFRESHED_EVENT,
  type SearchIndexRefreshedPayload,
  type SearchProgressPayload
} from '../../lib/searchEngine';
import {
  SEARCH_PANEL_ACTIVATE_EVENT,
  SEARCH_PANEL_CLOSED_EVENT,
  SEARCH_PANEL_EXPAND_GROUP_EVENT,
  SEARCH_PANEL_KEY_EVENT,
  SEARCH_PANEL_PIN_FOLDER_EVENT,
  SEARCH_PANEL_QUERY_EVENT,
  SEARCH_PANEL_SELECT_EVENT,
  type SearchPanelQueryPayload
} from '../../lib/searchPanel';
import { TRAY_PANEL_HOVER_EVENT } from '../../lib/trayPanel';
import type { SearchExpandableGroupId, SearchVisibleRowIdentity } from '../search/searchUxState';
import type { AnchoredPanelKind, PanelsController } from './topBarPanels.svelte';
import type { PinsController } from './topBarPins.svelte';
import type { SearchController } from './topBarSearch.svelte';
import type { SnipController } from './topBarSnip.svelte';
import type { TopBarRefs } from './topBarRefs';

const SEARCH_HOTKEY_TOGGLE_SEARCH_EVENT = EVENTS.searchToggleCentered;
const TERMINAL_HOTKEY_TOGGLE_TERMINAL_EVENT = EVENTS.terminalTogglePanel;
const STACK_BROWSER_HOTKEY_TOGGLE_STACK_BROWSER_EVENT = EVENTS.stackBrowserToggle;
const SPEECH_HOTKEY_TOGGLE_EVENT = EVENTS.speechToggle;
const STACK_POPUP_CLOSED_EVENT = EVENTS.stackPopupClosed;
const TOP_BAR_TERMINAL_ACTIVITY_EVENT = EVENTS.terminalPanelActivity;

export type { SpeechHotkeyActivation } from '../../ipc/events.js';
import type { SpeechHotkeyActivation } from '../../ipc/events.js';

export type TopBarEventTargets = {
  search: SearchController;
  panels: PanelsController;
  pins: PinsController;
  snip: SnipController;
  refs: TopBarRefs;
  toggleSpeech(activation: SpeechHotkeyActivation): void;
  isDisposed(): boolean;
};

const ANCHORED_PANELS: AnchoredPanelKind[] = ['audio', 'calendar', 'tray', 'terminal', 'command'];

export function topBarListeners(target: TopBarEventTargets): ListenerRegistration[] {
  const { search, panels, pins, snip } = target;
  const onUi = (handler: () => void) => () => {
    if (!target.isDisposed()) handler();
  };
  const command = () => document.querySelector('.command-button');
  return [
    // Requests addressed to the bar.
    () => listenHere(IPC_EVENTS.settingsOpenRequested, onUi(() => void panels.openSettings(document.querySelector('.shell-home-button')))),
    () => listenHere(IPC_EVENTS.processManagerOpenRequested, onUi(() => void panels.openProcessManagerFromRequest())),
    () => listenHere(EVENTS.processManagerOpen, () => { panels.processManagerOpen = true; }),
    () => listenHere(EVENTS.processManagerClosed, () => { panels.processManagerOpen = false; }),
    () => listenHere(IPC_EVENTS.quickCommandsToggle, onUi(() => void panels.toggleCommand(command()))),
    // Two senders share this event. A banner wake is `{ id }` with a NOTIFICATION id (claimed by Rust). The
    // hotkey / voice / CLI "needs input" request is `{ id, kind: 'command', focusInputs }` with a saved COMMAND id:
    // it reveals that command (never a claim), and opens its inputs form only for a literal `true`. Anything
    // without `kind: 'command'` stays on the notification path.
    () => listenHere<{ id: string; kind?: unknown; focusInputs?: unknown }>(IPC_EVENTS.quickCommandNotificationOpenPanel, ({ payload }) => {
      if (target.isDisposed() || typeof payload?.id !== 'string' || !payload.id) return;
      const id = payload.id;
      if (payload.kind === 'command') {
        void panels.queueTransition(() => panels.openCommand(command(), undefined, id, payload.focusInputs === true));
      } else {
        void panels.queueTransition(() => panels.openCommand(command(), id));
      }
    }),
    // The notification-center flyout activated a Quick Command completion: Rust parked its run under `{ id }` and the
    // command panel claims it, exactly like a banner click.
    () => listenHere<{ id: string }>(EVENTS.notificationCenterOpenCommandPanel, ({ payload }) => {
      if (target.isDisposed() || typeof payload?.id !== 'string' || !payload.id) return;
      const id = payload.id;
      void panels.queueTransition(() => panels.openCommand(command(), undefined, undefined, false, id));
    }),
    // Automation (CLI, voice) navigation. None of these activates a search result or writes anything itself:
    // theme selection still goes through the renderer's compare-and-swap and its unsaved-draft guard.
    () => listenHere<ThemeSelectRequest>(IPC_EVENTS.themeSelectRequested, ({ payload }) => {
      if (target.isDisposed() || typeof payload?.id !== 'string' || !payload.id) return;
      void requestShellThemeSelection(payload.id).catch((error) => console.error('Failed to select theme', error));
    }),
    () => listenHere<SearchPrefillRequest>(IPC_EVENTS.searchPrefillRequested, ({ payload }) => {
      if (target.isDisposed() || typeof payload?.query !== 'string') return;
      void search.prefillFromRequest(payload.query);
    }),
    () => listenHere<StackOpenPathRequest>(IPC_EVENTS.stackBrowserOpenPath, ({ payload }) => {
      if (target.isDisposed() || typeof payload?.path !== 'string' || !payload.path) return;
      void panels.openStackPath(payload.path, document.querySelector('.stack-browser-button'));
    }),
    // Snip handshake with the capture overlay.
    () => listenHere<unknown>(IPC_EVENTS.snipPrepareBar, (event) => { void snip.prepareBar(event.payload); }),
    () => listenHere<unknown>(IPC_EVENTS.snipReleaseBar, (event) => snip.releaseBar(event.payload)),
    () => listenHere<unknown>(IPC_EVENTS.snipHotkeyFeedback, (event) => snip.receiveHotkeyFeedback(event.payload)),
    // Hotkeys.
    () => listenHere(SEARCH_HOTKEY_TOGGLE_SEARCH_EVENT, () => search.toggleCenteredFromHotkey()),
    () => listenHere(TERMINAL_HOTKEY_TOGGLE_TERMINAL_EVENT, () => { void panels.toggle('terminal', target.refs.terminal); }),
    () => listenHere(STACK_BROWSER_HOTKEY_TOGGLE_STACK_BROWSER_EVENT, () => { void panels.toggleStackBrowserFromHotkey(); }),
    () => listenHere<SpeechHotkeyActivation>(SPEECH_HOTKEY_TOGGLE_EVENT, (event) => target.toggleSpeech(event.payload)),
    // Search panel webview.
    () => listenHere<SearchVisibleRowIdentity | string>(SEARCH_PANEL_ACTIVATE_EVENT, (event) => search.activateFromPanel(event.payload)),
    () => listenHere<SearchVisibleRowIdentity | string>(SEARCH_PANEL_SELECT_EVENT, (event) => search.selectVisibleRow(event.payload)),
    () => listenHere<SearchExpandableGroupId>(SEARCH_PANEL_EXPAND_GROUP_EVENT, (event) => search.expandGroup(event.payload)),
    () => listenHere<SearchPanelQueryPayload>(SEARCH_PANEL_QUERY_EVENT, (event) => search.receivePanelQuery(event.payload)),
    () => listenHere<string>(SEARCH_PANEL_KEY_EVENT, (event) => { search.applyKeyboardAction(event.payload); }),
    () => listenHere<string>(SEARCH_PANEL_PIN_FOLDER_EVENT, (event) => {
      // The selected folder belongs to the previous query while the new rows are pending.
      if (search.resultsStale) return;
      void pins.pinSearchFolder(event.payload).catch((error) => {
        console.error('Failed to pin stack folder', error);
      });
    }),
    () => listenHere<SearchActionRequest>(EVENTS.searchPanelAction, (event) => { void search.runPanelAction(event.payload); }),
    () => listenHere(SEARCH_PANEL_CLOSED_EVENT, () => search.handleNativeClosed()),
    () => listenHere<SearchProgressPayload>(SEARCH_ENGINE_PROGRESS_EVENT, (event) => search.runner.applyProgress(event.payload)),
    () => listenHere<SearchIndexRefreshedPayload>(SEARCH_INDEX_REFRESHED_EVENT, (event) => search.handleIndexRefreshed(event.payload)),
    // Panels and popups closing themselves.
    () => listenHere(STACK_POPUP_CLOSED_EVENT, () => { panels.stackBrowserOpen = false; }),
    ...ANCHORED_PANELS.map((kind): ListenerRegistration => () => listenHere(panels.closedEvent(kind), () => panels.markClosed(kind))),
    () => listenHere<unknown>(TRAY_PANEL_HOVER_EVENT, (event) => panels.receiveTrayHover(event.payload)),
    () => listenHere<{ active?: boolean; completed?: boolean }>(TOP_BAR_TERMINAL_ACTIVITY_EVENT, (event) => panels.receiveTerminalActivity(event.payload)),
    // Pins and their menu.
    () => listenHere<ContextMenuOverlaySelection>(CONTEXT_MENU_OVERLAY_SELECT_EVENT, (event) => {
      void pins.handleContextMenuSelection(event.payload).catch((error) => {
        console.error('Failed to apply top bar context menu action', error);
      });
    }),
    () => getCurrentWindow().onDragDropEvent((event) => {
      if (event.payload.type === 'drop') void pins.pinAndOpenDroppedFolders(event.payload.paths, target.refs.pinRail);
    })
  ];
}
