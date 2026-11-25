import { EVENTS } from '../../ipc/events.js';
import type { SearchActionRequest, SearchQueryPayload, SearchRowIdentity } from '../../ipc/bindings.js';
import { relayShellEvent, type ShellRelayEvent } from '../../ipc/relay.js';
import { serialInvoke } from '../../lib/ipcLane';

/**
 * Search panel -> top bar notifications. Every relay of this feature lives here. Rust fixes the
 * target (the top bar) and validates the payload; the lane keeps key, query, select and activate in
 * the order they were produced. Failures are logged; none may leave an unhandled rejection.
 */
export function createSearchPanelEmitter(
  onError: (error: unknown) => void = (error) => console.error('[jasonshell] search panel event failed', error)
) {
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
    query: (payload: SearchQueryPayload) => send({ event: EVENTS.searchPanelQuery, payload })
  };
}
