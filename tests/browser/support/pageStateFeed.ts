// Page-side adapter for state-feed fixtures: the typed strict mock IPC (tests/support/mockIpc.ts) plus the in-memory
// feed server (tests/support/mockStateFeed.ts) behind the REAL @tauri-apps/api transport, so a browser fixture drives
// the production `Channel` (transformCallback / ordered `{ message, index }` delivery) end to end.
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import { createMockIpc, type CommandHandlers, type MockIpcOptions } from '../../support/mockIpc';
import { createFakeStateFeed, type FakeStateFeed, type FakeStateFeedOptions } from '../../support/mockStateFeed';

export function installPageStateFeed(
  handlers: CommandHandlers,
  initial: Record<string, unknown> = {},
  options: MockIpcOptions & FakeStateFeedOptions & { label?: string } = {}
): { ipc: ReturnType<typeof createMockIpc>; feed: FakeStateFeed } {
  const label = options.label ?? 'top-bar';
  const ipc = createMockIpc(handlers, options);
  const feed = createFakeStateFeed(initial, options);
  mockWindows(label);
  mockIPC(
    (command, args) => (feed.handles(command)
      ? feed.invoke(command, (args ?? {}) as Record<string, unknown>, label)
      : ipc.invoke(command, (args ?? {}) as Record<string, unknown>)),
    { shouldMockEvents: true }
  );
  return { ipc, feed };
}
