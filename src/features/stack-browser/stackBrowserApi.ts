import { getCurrentWindow } from '@tauri-apps/api/window';
import { listenHere } from '../../ipc/subscriptions';
import {
  beginStackPopupFocusLossHold,
  commitStackLocalDrop,
  copyStackItems,
  deleteStackItems,
  emitStackFolderListingDiagnostics,
  endStackPopupFocusLossHold,
  extractStackArchive,
  getStackGitContext,
  getStackGitMetadata,
  getStackGitSummary,
  getStackPopupRequest,
  hideStackPopup,
  listStackFolder,
  listStackOpenWithCandidates,
  newStackFolder,
  newStackTextFile,
  openStackFolderInVscode,
  openStackGitRemoteUrl,
  openStackItem,
  openStackItemWithApp,
  openStackItemWithPicker,
  openStackTerminalHere,
  pasteStackItems,
  pinStackFolder,
  prepareStackLocalDrop,
  renameStackItem,
  resizeStackPopup,
  resolveStackItemIcons,
  revealStackItem,
  showStackItemProperties,
  startStackFileDrag,
  startStackFolderWatch,
  stopStackFolderWatch,
  suggestStackPaths,
  undoStackMove,
  type StackArchiveDestinationMode,
  type StackArchiveExtractor
} from '../../lib/stackPopup';

type ExtractWithOperation = (
  archivePath: string,
  destinationMode: StackArchiveDestinationMode,
  extractor: StackArchiveExtractor,
  operationId: string
) => ReturnType<typeof extractStackArchive>;

/** Everything the Stack Browser controllers ask of the backend, injectable for tests. */
export type StackBrowserApi = {
  beginFocusLossHold: typeof beginStackPopupFocusLossHold;
  endFocusLossHold: typeof endStackPopupFocusLossHold;
  commitLocalDrop: typeof commitStackLocalDrop;
  prepareLocalDrop: typeof prepareStackLocalDrop;
  copyItems: typeof copyStackItems;
  pasteItems: typeof pasteStackItems;
  deleteItems: typeof deleteStackItems;
  undoMove: typeof undoStackMove;
  extractArchive: ExtractWithOperation;
  emitListingDiagnostics: typeof emitStackFolderListingDiagnostics;
  getGitContext: typeof getStackGitContext;
  getGitMetadata: typeof getStackGitMetadata;
  getGitSummary: typeof getStackGitSummary;
  getPopupRequest: typeof getStackPopupRequest;
  hidePopup: typeof hideStackPopup;
  resizePopup: typeof resizeStackPopup;
  listFolder: typeof listStackFolder;
  listOpenWithCandidates: typeof listStackOpenWithCandidates;
  suggestPaths: typeof suggestStackPaths;
  resolveIcons: typeof resolveStackItemIcons;
  newFolder: typeof newStackFolder;
  newTextFile: typeof newStackTextFile;
  renameItem: typeof renameStackItem;
  openItem: typeof openStackItem;
  openItemWithApp: typeof openStackItemWithApp;
  openItemWithPicker: typeof openStackItemWithPicker;
  openFolderInVscode: typeof openStackFolderInVscode;
  openGitRemoteUrl: typeof openStackGitRemoteUrl;
  openTerminalHere: typeof openStackTerminalHere;
  pinFolder: typeof pinStackFolder;
  revealItem: typeof revealStackItem;
  showProperties: typeof showStackItemProperties;
  startFileDrag: typeof startStackFileDrag;
  startFolderWatch: typeof startStackFolderWatch;
  stopFolderWatch: typeof stopStackFolderWatch;
  /** The popup window this surface lives in (window-scoped listeners, visibility, focus, native drops). */
  /** Window queries and native window events only; custom events go through `listen`. */
  currentWindow: typeof getCurrentWindow;
  /** Rust addresses Stack events to this webview window, which a `Window`-kind listener never receives. */
  listen: typeof listenHere;
};

export const defaultStackBrowserApi: StackBrowserApi = {
  beginFocusLossHold: (...args) => beginStackPopupFocusLossHold(...args),
  endFocusLossHold: (...args) => endStackPopupFocusLossHold(...args),
  commitLocalDrop: (...args) => commitStackLocalDrop(...args),
  prepareLocalDrop: (...args) => prepareStackLocalDrop(...args),
  copyItems: (...args) => copyStackItems(...args),
  pasteItems: (...args) => pasteStackItems(...args),
  deleteItems: (...args) => deleteStackItems(...args),
  undoMove: (...args) => undoStackMove(...args),
  extractArchive: extractStackArchive as unknown as ExtractWithOperation,
  emitListingDiagnostics: (...args) => emitStackFolderListingDiagnostics(...args),
  getGitContext: (...args) => getStackGitContext(...args),
  getGitMetadata: (...args) => getStackGitMetadata(...args),
  getGitSummary: (...args) => getStackGitSummary(...args),
  getPopupRequest: (...args) => getStackPopupRequest(...args),
  hidePopup: (...args) => hideStackPopup(...args),
  resizePopup: (...args) => resizeStackPopup(...args),
  listFolder: (...args) => listStackFolder(...args),
  listOpenWithCandidates: (...args) => listStackOpenWithCandidates(...args),
  suggestPaths: (...args) => suggestStackPaths(...args),
  resolveIcons: (...args) => resolveStackItemIcons(...args),
  newFolder: (...args) => newStackFolder(...args),
  newTextFile: (...args) => newStackTextFile(...args),
  renameItem: (...args) => renameStackItem(...args),
  openItem: (...args) => openStackItem(...args),
  openItemWithApp: (...args) => openStackItemWithApp(...args),
  openItemWithPicker: (...args) => openStackItemWithPicker(...args),
  openFolderInVscode: (...args) => openStackFolderInVscode(...args),
  openGitRemoteUrl: (...args) => openStackGitRemoteUrl(...args),
  openTerminalHere: (...args) => openStackTerminalHere(...args),
  pinFolder: (...args) => pinStackFolder(...args),
  revealItem: (...args) => revealStackItem(...args),
  showProperties: (...args) => showStackItemProperties(...args),
  startFileDrag: (...args) => startStackFileDrag(...args),
  startFolderWatch: (...args) => startStackFolderWatch(...args),
  stopFolderWatch: (...args) => stopStackFolderWatch(...args),
  currentWindow: () => getCurrentWindow(),
  listen: listenHere
};
