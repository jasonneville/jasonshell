// Feed commands for the hand-written bridge fixtures (the `@tauri-apps/api/core` stand-ins of tests/browser/*/bridge.ts).
// One call serves all three state-feed commands for the fixture's window: the `ui-state` topic goes to the shared UI-state
// stand-in (tests/browser/support/mockRustUiState.ts, which also models save/migrate), every other topic to the in-memory
// feed server (tests/support/mockStateFeed.ts). The bridge keeps its own `Channel` class: the production store hands it
// to `subscribe_state`, and the server delivers frames through its `onmessage`.
import { createFakeStateFeed, FEED_COMMANDS, type FakeStateFeedOptions } from '../../support/mockStateFeed';
import { handleUiStateCommand, NOT_HANDLED } from './mockRustUiState';

export { NOT_HANDLED };

export function createBridgeFeed(label: string, initial: Record<string, unknown> = {}, options: FakeStateFeedOptions = {}) {
  const feed = createFakeStateFeed(initial, options);
  /** Handle a feed command or a UI-state write; `NOT_HANDLED` for everything else. */
  function handle(command: string, args: unknown): unknown {
    const payload = (args ?? {}) as Record<string, unknown>;
    if ((FEED_COMMANDS as readonly string[]).includes(command)) {
      return payload.topic === 'ui-state' ? handleUiStateCommand(command, payload) : feed.invoke(command, payload, label);
    }
    return handleUiStateCommand(command, payload);
  }
  return { feed, handle };
}
