import { commands } from '../../ipc/bindings.js';
import type { NoteSearchActivationRequest, RunSearchResultActionResponse, SearchActionRequest } from '../../ipc/bindings.js';
import { EVENTS } from '../../ipc/events.js';
import { relayShellEvent } from '../../ipc/relay.js';

/** Rust re-resolves the row and revalidates everything; a transport failure reads like any other refusal. */
export async function runSearchAction(request: SearchActionRequest): Promise<RunSearchResultActionResponse> {
  try {
    return await commands.runSearchResultAction(request);
  } catch (error) {
    console.error('Search result action failed', error);
    const message = error instanceof Error && error.message ? error.message : 'The action could not be run';
    return { outcome: 'refused', code: 'failed', message };
  }
}

/** The default activation of a row counts as one use of it (Rust does this itself for result actions). Never blocks or fails it. */
export function noteSearchActivation(request: NoteSearchActivationRequest): void {
  if (!request.recordKey) return;
  commands.noteSearchActivation(request).catch((error) => console.error('Failed to note a search activation', error));
}

/** Answer the search panel webview; it matches the request id and ignores anything it no longer waits for. */
export async function replyToSearchAction(requestId: string, response: RunSearchResultActionResponse): Promise<void> {
  try {
    await relayShellEvent({ event: EVENTS.searchPanelActionResult, payload: { requestId, response } });
  } catch (error) {
    console.error('Failed to answer the search action panel', error);
  }
}
