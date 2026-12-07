import { EVENTS } from '../ipc/events.js';
import { invoke } from '../ipc/invoke.js';
import { IPC_COMMANDS } from '../ipc/commands.js';
import { isEverythingSetupConsentAllowed } from './searchSettings.js';
import type { SearchHideReason, SearchScopeHint } from '../ipc/bindings.js';
import { FIRST_PAINT_KEYS, uiState, type UiStateClient } from './uiState.js';
import type { EverythingSetupConsentRequest, EverythingSetupResult } from './searchSettings';

export const SEARCH_PANEL_LABEL = 'search-panel';
export const SEARCH_PANEL_UPDATE_EVENT = EVENTS.searchPanelUpdate;
export const SEARCH_PANEL_ACTIVATE_EVENT = EVENTS.searchPanelActivate;
export const SEARCH_PANEL_SELECT_EVENT = EVENTS.searchPanelSelect;
export const SEARCH_PANEL_SELECTION_EVENT = EVENTS.searchPanelSelection;
export const SEARCH_PANEL_QUERY_EVENT = EVENTS.searchPanelQuery;
export const SEARCH_PANEL_KEY_EVENT = EVENTS.searchPanelKey;
export const SEARCH_PANEL_PIN_FOLDER_EVENT = EVENTS.searchPanelPinFolder;
export const SEARCH_PANEL_EXPAND_GROUP_EVENT = EVENTS.searchPanelExpandGroup;
export const SEARCH_PANEL_INTERACTION_EVENT = EVENTS.searchPanelInteraction;
export const SEARCH_PANEL_CLOSED_EVENT = EVENTS.searchPanelClosed;

export const SEARCH_RESULT_KINDS = [
  'app',
  'window',
  'folder',
  'file',
  'command',
  'setting',
  'calculator',
  'web',
  'bookmark',
  'clipboard',
  'windowAction'
] as const;
export type SearchPanelResultKind = (typeof SEARCH_RESULT_KINDS)[number];

export const SEARCH_PROVIDER_IDS = [
  'apps',
  'settings',
  'local',
  'openWindows',
  'everything',
  'windowsSearch',
  'warmedCache',
  'commands',
  'calculator',
  'web',
  'bookmarks',
  'clipboard',
  'windowActions',
  'plugins'
] as const;
export type SearchProviderId = (typeof SEARCH_PROVIDER_IDS)[number];

export const SEARCH_PROVIDER_HEALTH_STATES = [
  'ready',
  'degraded',
  'unavailable',
  'indexing',
  'adminRequired',
  'disabled'
] as const;
export type ProviderHealthState = (typeof SEARCH_PROVIDER_HEALTH_STATES)[number];

export const SEARCH_PROVIDER_HEALTH_REASON_CODES = [
  'sdkMissing',
  'ipcUnavailable',
  'serviceUnavailable',
  'notInstalled',
  'notRunning',
  'userDisabled',
  'checksumBlocked',
  'licenseBlocked',
  'fallbackActive'
] as const;
export type ProviderHealthReasonCode = (typeof SEARCH_PROVIDER_HEALTH_REASON_CODES)[number];

export const SEARCH_ACTIVATION_KINDS = [
  'openApp',
  'focusWindow',
  'openFile',
  'openFolder',
  'runCommand',
  'openSetting',
  'runControlPanel',
  'copyCalculatorResult',
  'openWebUrl',
  'openBookmark',
  'clipboardEntry',
  'windowSnap'
] as const;
export type SearchActivationKind = (typeof SEARCH_ACTIVATION_KINDS)[number];

export const CENTERED_SEARCH_CLOSE_REASONS = [
  'escape',
  'outsideClick',
  'focusLoss',
  'activation',
  'settingsChanged'
] as const;
export type CenteredSearchCloseReason = (typeof CENTERED_SEARCH_CLOSE_REASONS)[number];

export type ProviderHealthContract = {
  providerId: SearchProviderId;
  state: ProviderHealthState;
  reasonCode?: ProviderHealthReasonCode;
  message: string;
  canRequestSetup: boolean;
  checkedAtIso: string;
};

export type SearchActivationRequest = {
  resultId: string;
  providerId: SearchProviderId;
  actionId: string;
  kind: SearchActivationKind;
  recordKey: string;
  payload: Record<string, string | number | boolean>;
  requiresConfirmation: boolean;
};

export type SearchActivationResult = {
  resultId: string;
  handled: boolean;
  message?: string;
};

export type CenteredSearchSurfaceContract = {
  label: 'search-panel' | 'centered-search';
  mode: 'centeredHotkey';
  requestId: string;
  query: string;
  sequence: number;
  anchor: 'screenCenter';
  closeReasons: CenteredSearchCloseReason[];
  accessibility: {
    role: 'combobox';
    listboxId: string;
    activeOptionId?: string;
  };
};

export type SearchPanelResult = {
  id: string;
  providerId?: string;
  kind: SearchPanelResultKind;
  title: string;
  subtitle: string;
  terms: string;
  priority: number;
  score?: number;
  iconUrl?: string;
  path?: string;
  url?: string;
  actionId?: string;
  actionArgs?: string[];
  copyText?: string;
  autoCompleteText?: string;
  titleHighlightData?: number[];
  subtitleHighlightData?: number[];
  recordKey?: string;
  matchReason?: string;
  /** Per-scope extra row beyond the top-N cut: shown only in a specific scope, never in All/anchored. */
  reserve?: boolean;
  runCount?: number;
  topMost?: boolean;
  providerHealth?: ProviderHealthState;
};

export type SearchPanelPayload = {
  query: string;
  results: SearchPanelResult[];
  selectedIndex: number;
  statusMessage: string;
  presentation?: 'anchored' | 'centered';
  phase?: 'typing' | 'local' | 'provider' | 'complete' | 'error';
  sequence?: number;
};

export type SearchPanelQueryPayload = {
  query: string;
  inputSequence: number;
  /** A narrowed scope picked in the panel; Rust searches only the clipboard history for `clipboard`. */
  scope?: SearchScopeHint;
};

export type ShowSearchPanelRequest = {
  anchorLeft: number;
  anchorWidth: number;
};

export type CenteredSearchPanelSize = {
  width: number;
  height: number;
};

export type ShowCenteredSearchPanelRequest = CenteredSearchPanelSize;

export function showSearchPanel(request: ShowSearchPanelRequest): Promise<void> {
  return invoke(IPC_COMMANDS.showSearchPanel, { request });
}

export function showCenteredSearchPanel(request: ShowCenteredSearchPanelRequest): Promise<void> {
  return invoke(IPC_COMMANDS.showCenteredSearchPanel, { request });
}

/** `commit: true` is sent once, with the final size, when a drag ends: Rust then remembers it. */
export function resizeSearchPanel(request: CenteredSearchPanelSize & { commit?: boolean }): Promise<void> {
  return invoke(IPC_COMMANDS.resizeSearchPanel, { request });
}

/** `activation`: a result or action ran and the program it starts needs the foreground, so no exit motion. */
export function hideSearchPanel(reason?: SearchHideReason): Promise<void> {
  return invoke(IPC_COMMANDS.hideSearchPanel, reason ? { reason } : undefined);
}

export function publishSearchPanel(payload: SearchPanelPayload): Promise<void> {
  return invoke(IPC_COMMANDS.publishSearchPanel, { payload });
}

/** Selection-only change of the published payload `sequence`: the panel applies it when the row at `index` is `recordKey`. */
export type SearchPanelSelection = {
  sequence: number;
  index: number;
  recordKey?: string;
};

export function publishSearchPanelSelection(selection: SearchPanelSelection): Promise<void> {
  return invoke(IPC_COMMANDS.publishSearchPanelSelection, { selection });
}

export function getSearchPanelPayload(): Promise<SearchPanelPayload | null> {
  return invoke(IPC_COMMANDS.getSearchPanelPayload);
}

export function openShellPath(path: string): Promise<void> {
  return invoke(IPC_COMMANDS.openShellPath, { path });
}

export function launchAppPath(path: string): Promise<void> {
  return invoke(IPC_COMMANDS.launchAppPath, { path });
}

export function runControlPanel(args?: string[]): Promise<void> {
  return invoke(IPC_COMMANDS.runControlPanel, { args });
}

export function openSearchUrl(url: string): Promise<void> {
  return invoke(IPC_COMMANDS.openSearchUrl, { url });
}

export function copySearchText(text: string): Promise<void> {
  return invoke(IPC_COMMANDS.copySearchText, { text });
}

export type SearchQuickCommandRunResult =
  | { outcome: 'started'; runId: string; processId: number }
  /** Nothing was launched: the command asks for input only the Quick Commands panel can give. */
  | { outcome: 'openPanel'; commandId: string; reason?: 'runtimeInput' | 'declaredInputs' };

export function runSearchQuickCommand(id: string): Promise<SearchQuickCommandRunResult> {
  return invoke(IPC_COMMANDS.runSearchQuickCommand, { request: { id } });
}

export function searchResultActionId(result: Pick<SearchPanelResult, 'actionId' | 'kind'>): SearchActivationKind {
  if (result.actionId && SEARCH_ACTIVATION_KINDS.includes(result.actionId as SearchActivationKind)) {
    return result.actionId as SearchActivationKind;
  }
  switch (result.kind) {
    case 'app':
      return 'openApp';
    case 'window':
      return 'focusWindow';
    case 'file':
      return 'openFile';
    case 'folder':
      return 'openFolder';
    case 'setting':
      return 'openSetting';
    case 'calculator':
      return 'copyCalculatorResult';
    case 'web':
      return 'openWebUrl';
    case 'bookmark':
      return 'openBookmark';
    case 'command':
      return 'runCommand';
    case 'clipboard':
      return 'clipboardEntry';
    case 'windowAction':
      return 'windowSnap';
  }
}

export function isProviderHealthContract(value: unknown): value is ProviderHealthContract {
  const record = asRecord(value);
  return Boolean(
    record &&
      enumValue(SEARCH_PROVIDER_IDS, record.providerId) &&
      enumValue(SEARCH_PROVIDER_HEALTH_STATES, record.state) &&
      (record.reasonCode === undefined ||
        enumValue(SEARCH_PROVIDER_HEALTH_REASON_CODES, record.reasonCode)) &&
      typeof record.message === 'string' &&
      typeof record.canRequestSetup === 'boolean' &&
      typeof record.checkedAtIso === 'string' &&
      !Number.isNaN(Date.parse(record.checkedAtIso))
  );
}

export function isSearchActivationRequest(value: unknown): value is SearchActivationRequest {
  const record = asRecord(value);
  return Boolean(
    record &&
      typeof record.resultId === 'string' &&
      enumValue(SEARCH_PROVIDER_IDS, record.providerId) &&
      typeof record.actionId === 'string' &&
      enumValue(SEARCH_ACTIVATION_KINDS, record.kind) &&
      record.actionId === record.kind &&
      typeof record.recordKey === 'string' &&
      isActivationPayload(record.payload) &&
      typeof record.requiresConfirmation === 'boolean'
  );
}

export function isCenteredSearchSurfaceContract(
  value: unknown
): value is CenteredSearchSurfaceContract {
  const record = asRecord(value);
  const accessibility = asRecord(record?.accessibility);
  return Boolean(
    record &&
      (record.label === 'search-panel' || record.label === 'centered-search') &&
      record.mode === 'centeredHotkey' &&
      typeof record.requestId === 'string' &&
      typeof record.query === 'string' &&
      Number.isInteger(record.sequence) &&
      record.anchor === 'screenCenter' &&
      Array.isArray(record.closeReasons) &&
      record.closeReasons.every((reason) => enumValue(CENTERED_SEARCH_CLOSE_REASONS, reason)) &&
      accessibility &&
      accessibility.role === 'combobox' &&
      typeof accessibility.listboxId === 'string' &&
      (accessibility.activeOptionId === undefined ||
        typeof accessibility.activeOptionId === 'string')
  );
}

export function isSearchPanelQueryPayload(value: unknown): value is SearchPanelQueryPayload {
  const record = asRecord(value);
  const inputSequence = record?.inputSequence;
  return Boolean(
    record &&
      typeof record.query === 'string' &&
      typeof inputSequence === 'number' &&
      Number.isSafeInteger(inputSequence) &&
      inputSequence >= 0 &&
      (record.scope === undefined || record.scope === 'clipboard')
  );
}

export { isEverythingSetupConsentAllowed };

export const DEFAULT_CENTERED_SEARCH_PANEL_SIZE: CenteredSearchPanelSize = {
  width: 720,
  height: 560
};
const CENTERED_SEARCH_PANEL_MIN_WIDTH = 420;
const CENTERED_SEARCH_PANEL_MIN_HEIGHT = 320;
const CENTERED_SEARCH_PANEL_MAX_WIDTH = 1_200;
const CENTERED_SEARCH_PANEL_MAX_HEIGHT = 900;

export function clampCenteredSearchPanelSize(size: CenteredSearchPanelSize): CenteredSearchPanelSize {
  return {
    width: clampInteger(size.width, CENTERED_SEARCH_PANEL_MIN_WIDTH, CENTERED_SEARCH_PANEL_MAX_WIDTH),
    height: clampInteger(size.height, CENTERED_SEARCH_PANEL_MIN_HEIGHT, CENTERED_SEARCH_PANEL_MAX_HEIGHT)
  };
}

/** Rust's confirmed size, else the first-paint cache (legacy `{width, height}`), else the default. Always clamped. */
export function readCenteredSearchPanelSize(client: UiStateClient = uiState()): CenteredSearchPanelSize {
  const confirmed = asRecord(client.section('searchPanel')?.value);
  let record = confirmed;
  if (!record) {
    try {
      const raw = client.firstPaintStorage()?.getItem(FIRST_PAINT_KEYS.searchPanel);
      record = raw ? asRecord(JSON.parse(raw)) : null;
    } catch {
      record = null;
    }
  }
  if (typeof record?.width !== 'number' || typeof record?.height !== 'number') {
    return DEFAULT_CENTERED_SEARCH_PANEL_SIZE;
  }
  return clampCenteredSearchPanelSize({ width: record.width, height: record.height });
}

/**
 * The size to apply and later commit. Persistence is Rust's (`resizeSearchPanel({ commit: true })`): this window
 * has no UI-state save grant, so nothing is written here.
 */
export function writeCenteredSearchPanelSize(size: CenteredSearchPanelSize): CenteredSearchPanelSize {
  return clampCenteredSearchPanelSize(size);
}

function enumValue<const T extends readonly string[]>(values: T, value: unknown): value is T[number] {
  return typeof value === 'string' && values.includes(value);
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return value && typeof value === 'object' && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function isActivationPayload(value: unknown): value is Record<string, string | number | boolean> {
  const record = asRecord(value);
  return Boolean(
    record &&
      Object.values(record).every(
        (item) => typeof item === 'string' || typeof item === 'number' || typeof item === 'boolean'
      )
  );
}

function clampInteger(value: number, min: number, max: number): number {
  return Number.isFinite(value) ? Math.round(Math.max(min, Math.min(value, max))) : min;
}
