import type { SearchPanelPayload } from './searchPanel';

export type SearchPanelAnchorState = {
  left: number;
  width: number;
};

export function shouldApplySystemSearchResponse(
  requestQuery: string,
  requestSequence: number,
  currentQuery: string,
  currentSequence: number
) {
  return requestSequence === currentSequence && requestQuery === currentQuery.trim();
}

export function shouldRetryIndexedSearch(resultsLength: number, refreshAttempt: number) {
  return resultsLength === 0 && refreshAttempt < 2;
}

export function shouldRefreshSystemSearchAfterIndexUpdate(
  searchOpen: boolean,
  currentQuery: string
) {
  return searchOpen && currentQuery.trim().length > 0;
}

export function searchPanelAnchorState(rect: Pick<DOMRect, 'left' | 'width'>): SearchPanelAnchorState {
  return {
    left: Math.round(rect.left),
    width: Math.round(rect.width)
  };
}

export function shouldShowSearchPanelForAnchor(
  searchOpen: boolean,
  previousAnchor: SearchPanelAnchorState | null,
  nextAnchor: SearchPanelAnchorState
) {
  return !searchOpen
    || !previousAnchor
    || previousAnchor.left !== nextAnchor.left
    || previousAnchor.width !== nextAnchor.width;
}

const FIELD = '\u0001';
const ROW = '\u0002';

/** Icons are data URLs of several KB: a length plus an FNV-1a hash of the whole string stands for them. */
function iconSignature(iconUrl: string | undefined): string {
  if (!iconUrl) return '';
  if (iconUrl.length <= 48) return iconUrl;
  let hash = 0x811c9dc5;
  for (let i = 0; i < iconUrl.length; i += 1) {
    hash = Math.imul(hash ^ iconUrl.charCodeAt(i), 0x01000193);
  }
  return `${iconUrl.length}:${(hash >>> 0).toString(36)}`;
}

/**
 * Changes when anything the panel renders changes. Built by concatenation: serializing every row to JSON on
 * each publish was the cost of a selection-only change (FE-08).
 */
export function searchPanelPayloadSignature(payload: SearchPanelPayload): string {
  let signature = [
    payload.query,
    payload.phase ?? '',
    payload.presentation ?? '',
    payload.sequence ?? '',
    payload.selectedIndex,
    payload.statusMessage,
    payload.results.length
  ].join(FIELD);
  for (const result of payload.results) {
    signature += ROW
      + [
        result.id,
        result.providerId ?? '',
        result.kind,
        result.title,
        result.subtitle,
        result.terms,
        result.priority,
        iconSignature(result.iconUrl),
        result.path ?? '',
        result.url ?? '',
        result.actionId ?? '',
        result.actionArgs ? result.actionArgs.join(FIELD) : '',
        result.recordKey ?? '',
        result.reserve === true ? 'reserve' : '',
        result.runCount ?? '',
        result.topMost ?? ''
      ].join(FIELD);
  }
  return signature;
}

export function shouldPublishSearchPanelPayload(
  previousSignature: string | null,
  payload: SearchPanelPayload
) {
  return previousSignature !== searchPanelPayloadSignature(payload);
}
