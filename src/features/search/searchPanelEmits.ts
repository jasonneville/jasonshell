import { EVENTS } from '../../ipc/events.js';
import type { SearchActionRequest, SearchQueryPayload, SearchRowIdentity } from '../../ipc/bindings.js';
import { relayShellEvent, type ShellRelayEvent } from '../../ipc/relay.js';
import { serialInvoke } from '../../lib/ipcLane';

const QUERY_RETRY_DELAY_MS = 150;

/**
 * Search panel -> top bar notifications. Every relay of this feature lives here. Rust fixes the
 * target (the top bar) and validates the payload; the lane keeps key, query, select and activate in
 * the order they were produced. Failures are logged; none may leave an unhandled rejection.
 */
export function createSearchPanelEmitter(
  onError: (error: unknown) => void = (error) => console.error('[jasonshell] search panel event failed', error),
  /** A query relay that failed twice; the panel shows "Search unavailable". Defaults to `onError`. */
  onQueryError: (error: unknown) => void = onError,
  /** The latest query relay got through (first try or retry). */
  onQuerySent: () => void = () => undefined
) {
  let latestQuery = 0;
  let retryPending = false;
  const send = (event: ShellRelayEvent): void => {
    try {
      void serialInvoke('search-panel-relay', () => relayShellEvent(event)).catch(onError);
    } catch (error) {
      onError(error);
    }
  };
  return {
    activate: (payload: SearchRowIdentity) => send({ event: EVENTS.searchPanelActivate, payload }),
    select: (payload: SearchRowIdentity) => send({ event: EVENTS.searchPanelSelect, payload }),
    interaction: () => send({ event: EVENTS.searchPanelInteraction }),
    pinFolder: (path: string) => send({ event: EVENTS.searchPanelPinFolder, payload: path }),
    /** The caller waits for an answer, so it also learns when the request never left. */
    action: (payload: SearchActionRequest): Promise<void> =>
      serialInvoke('search-panel-relay', () => relayShellEvent({ event: EVENTS.searchPanelAction, payload })),
    key: (key: string) => send({ event: EVENTS.searchPanelKey, payload: key }),
    /** The panel hid or emptied: a pending query retry must not replay a stale query. */
    cancelQuery: () => { latestQuery += 1; retryPending = false; },
    /** Cancel only a failed relay waiting for its retry; a query still in flight is left alone. */
    cancelPendingQueryRetry: () => { if (retryPending) latestQuery += 1; },
    /**
     * A query is idempotent, so a failed relay is retried once, and only while it is still the latest.
     * Activate/action relays are never retried (a replay could launch twice).
     */
    query: (payload: SearchQueryPayload): void => {
      const token = ++latestQuery;
      const attempt = () => serialInvoke('search-panel-relay', () => relayShellEvent({ event: EVENTS.searchPanelQuery, payload }));
      const run = (retriesLeft: number) => {
        let pending: Promise<void>;
        try {
          pending = attempt();
        } catch (error) {
          if (token === latestQuery) onQueryError(error);
          return;
        }
        pending.then(() => {
          if (token === latestQuery) onQuerySent();
        }, (error) => {
          if (token !== latestQuery) return;
          if (retriesLeft <= 0) {
            onQueryError(error);
            return;
          }
          retryPending = true;
          setTimeout(() => {
            retryPending = false;
            if (token === latestQuery) run(retriesLeft - 1);
          }, QUERY_RETRY_DELAY_MS);
        });
      };
      run(1);
    }
  };
}
