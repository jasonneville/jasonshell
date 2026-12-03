// Quick Commands declared inputs, Phase 2: renderer-side IPC shapes. The old `{ id }` run payload is unchanged,
// values travel in `inputs`, remembered values come from Rust, and the `inputs` transcript line is inert.
import { describe, expect, it } from 'vitest';
import {
  deriveQuickCommandPendingInputRequest,
  getQuickCommandInputMemory,
  mergeQuickCommandRunHistoryEntry,
  quickCommandRunRequest,
  runQuickCommand
} from '../../src/lib/quickCommands';
import { tauriMocks } from './setup';

const invokeCalls = (command: string) => tauriMocks().invoke.mock.calls.filter(([name]) => name === command);

describe('run_quick_command payload', () => {
  it('keeps the old { id } shape when no values are supplied', async () => {
    tauriMocks().invoke.mockResolvedValue({ runId: 'run-1', processId: 1 });
    await runQuickCommand({ id: 'build' });
    expect(invokeCalls('run_quick_command')).toHaveLength(1);
    expect(invokeCalls('run_quick_command')[0][1]).toEqual({ request: { id: 'build' } });
  });

  it('sends supplied values as name/value pairs and never invents extra fields', async () => {
    tauriMocks().invoke.mockResolvedValue({ runId: 'run-1', processId: 1 });
    await runQuickCommand({ id: 'release', inputs: [{ name: 'tag', value: 'v1.2.0' }, { name: 'token', value: 'ghp_x' }] } as never);
    expect(invokeCalls('run_quick_command')[0][1]).toEqual({
      request: { id: 'release', inputs: [{ name: 'tag', value: 'v1.2.0' }, { name: 'token', value: 'ghp_x' }] }
    });
  });

  it('builds the request through quickCommandRunRequest and still rejects a blank id', () => {
    expect(quickCommandRunRequest('build')).toEqual({ id: 'build' });
    expect(quickCommandRunRequest('release', [{ name: 'tag', value: 'v1' }])).toEqual({ id: 'release', inputs: [{ name: 'tag', value: 'v1' }] });
    expect(() => quickCommandRunRequest('   ')).toThrow();
  });
});

describe('get_quick_command_input_memory', () => {
  it('asks Rust for the remembered text values of one command', async () => {
    tauriMocks().invoke.mockResolvedValue([{ name: 'tag', value: 'v1.2.0' }]);
    const values = await getQuickCommandInputMemory('release');
    expect(invokeCalls('get_quick_command_input_memory')[0][1]).toEqual({ request: { id: 'release' } });
    expect(values).toEqual([{ name: 'tag', value: 'v1.2.0' }]);
  });

  it('treats a missing or malformed reply as nothing remembered', async () => {
    tauriMocks().invoke.mockResolvedValue(null);
    expect(await getQuickCommandInputMemory('release')).toEqual([]);
    tauriMocks().invoke.mockResolvedValue([{ name: 'tag' }, 'x', { name: 7, value: 'y' }, { name: 'ok', value: 'fine' }]);
    expect(await getQuickCommandInputMemory('release')).toEqual([{ name: 'ok', value: 'fine' }]);
  });
});

describe('the inputs transcript line', () => {
  const line = {
    kind: 'inputs', body: 'JS_INPUT_TAG=v1.2.0\nGH_TOKEN=[secret]', requestId: null, prompt: null,
    secret: false, redacted: false, maxLength: null, sequence: 2, atEpochMs: 11, pending: false
  };
  const run = (transcript: unknown[]) => ({
    runId: 'run-1', commandId: 'release', processId: 7, startedAtEpochMs: 10, finishedAtEpochMs: 0, exitCode: null,
    stdout: '', stderr: '', transcript, stdoutTruncated: false, stderrTruncated: false, running: true
  }) as never;

  it('never becomes a pending input request', () => {
    expect(deriveQuickCommandPendingInputRequest(run([line]))).toBeNull();
  });

  it('does not hide or replace a real pending request that follows it', () => {
    const request = {
      kind: 'input-request', body: '', requestId: 'req-1', prompt: 'Name?', secret: false, redacted: false,
      maxLength: 64, sequence: 3, atEpochMs: 12, pending: true
    };
    expect(deriveQuickCommandPendingInputRequest(run([line, request]))).toMatchObject({ requestId: 'req-1', prompt: 'Name?' });
  });

  it('survives history merging with its kind and masked body intact', () => {
    const merged = mergeQuickCommandRunHistoryEntry(null, run([line]));
    expect(merged.transcript).toHaveLength(1);
    expect(merged.transcript[0]).toMatchObject({ kind: 'inputs', body: 'JS_INPUT_TAG=v1.2.0\nGH_TOKEN=[secret]', pending: false });
  });
});
