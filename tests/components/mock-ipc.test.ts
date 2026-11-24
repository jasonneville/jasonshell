import { describe, expect, it } from 'vitest';
import { createMockEvents, createMockIpc, isKnownCommand } from '../support/mockIpc';

describe('createMockIpc', () => {
  it('routes known commands to typed handlers and records calls', async () => {
    const ipc = createMockIpc({ get_audio_state: () => ({ masterVolumePercent: 1 }) });
    await expect(ipc.invoke('get_audio_state')).resolves.toEqual({ masterVolumePercent: 1 });
    expect(ipc.callsOf('get_audio_state')).toHaveLength(1);
  });

  it('fails strictly on known-but-unhandled commands and always on unknown commands (contract drift)', async () => {
    const ipc = createMockIpc();
    await expect(ipc.invoke('get_audio_state')).rejects.toThrow('Unhandled IPC command');
    await expect(ipc.invoke('renamed_command_that_rust_no_longer_has')).rejects.toThrow('Unknown IPC command');
    const lenient = createMockIpc({}, { strict: false });
    await expect(lenient.invoke('get_audio_state')).resolves.toBeUndefined();
    await expect(lenient.invoke('also_not_real')).rejects.toThrow('Unknown IPC command');
  });

  it('rejects registering a handler for a command that does not exist', () => {
    const ipc = createMockIpc();
    expect(() => ipc.on('not_a_command' as never, (() => undefined) as never)).toThrow('Unknown IPC command registered');
    expect(isKnownCommand('get_audio_state')).toBe(true);
  });
});

describe('createMockEvents', () => {
  it('delivers payloads to listeners, supports unlisten and counts listeners', async () => {
    const events = createMockEvents();
    const seen: unknown[] = [];
    const unlisten = await events.listen('x', (event) => seen.push(event.payload));
    await events.emit('x', 1);
    expect(events.listenerCount('x')).toBe(1);
    unlisten();
    await events.emit('x', 2);
    expect(seen).toEqual([1]);
    expect(events.listenerCount('x')).toBe(0);
  });
});
