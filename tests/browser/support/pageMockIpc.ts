// Page-side adapter: the typed, strict mock from tests/support/mockIpc.ts behind the real @tauri-apps/api
// invoke/listen transport (mockIPC), so browser fixtures exercise production code paths unchanged.
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import { createMockIpc, type CommandHandlers, type MockIpcOptions } from '../../support/mockIpc';

export function installPageMockIpc(handlers: CommandHandlers, options: MockIpcOptions & { label?: string } = {}) {
  const ipc = createMockIpc(handlers, options);
  mockWindows(options.label ?? 'main');
  mockIPC((command, args) => ipc.invoke(command, (args ?? {}) as Record<string, unknown>), { shouldMockEvents: true });
  return ipc;
}
