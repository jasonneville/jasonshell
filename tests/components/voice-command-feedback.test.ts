// Voice command feedback in the speech indicator (busy notice) and in the top-bar mic announcement.
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import SpeechIndicatorSurface from '../../src/components/SpeechIndicatorSurface.svelte';
import TopBarMicControl from '../../src/components/TopBarMicControl.svelte';
import * as orbRenderer from '../../src/lib/speechIndicatorOrb';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import type { SpeechStatusEvent, VoiceFeedback } from '../../src/ipc/events';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { tauriMocks } from './setup';

let events = createMockEvents();
// Rust owns the session status: the `speech-status` feed carries the latest transition. The speech indicator window
// alone also gets a busy notice; the top bar's projection of the same transition is the real session status.
let feed: FakeStateFeed;
let real: SpeechStatusEvent;
let latest: SpeechStatusEvent;

function installFeed(label: 'speech-indicator' | 'top-bar', ipc: ReturnType<typeof createMockIpc>) {
  resetStateFeedsForTests();
  real = { status: 'idle', nonce: null };
  latest = real;
  feed = createFakeStateFeed({ 'speech-status': real });
  feed.project('speech-status', (window) => (window === 'top-bar' ? real : latest));
  tauriMocks().invoke.mockImplementation(feed.wrap(ipc.invoke as never, label));
}

const settle = async () => { for (let turn = 0; turn < 6; turn += 1) { await Promise.resolve(); await tick(); } };
const send = async (event: SpeechStatusEvent) => {
  latest = event;
  // A busy notice rides on a status without changing the session; a command that ENDED busy is a real transition.
  const notice = event.command?.kind === 'busy' && event.status !== 'commandDone';
  if (!notice) real = event;
  feed.publish('speech-status', event);
  await settle();
};
const busy = { kind: 'busy' } as const satisfies VoiceFeedback;

beforeEach(() => {
  events = createMockEvents();
  const ipc = createMockIpc({
    capture_speech_paste_target: () => 41,
    start_speech_capture: () => ({ nonce: 7, status: 'recording' }),
    stop_speech_capture: () => ({ nonce: 7, status: 'transcribing' })
  });
  installFeed('speech-indicator', ipc);
  tauriMocks().listen.mockImplementation(events.listen);
});

describe('speech indicator busy notice', () => {
  let setActive: ReturnType<typeof vi.fn<(active: boolean) => void>>;

  beforeEach(() => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'performance', 'requestAnimationFrame', 'cancelAnimationFrame'] });
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
    setActive = vi.fn<(active: boolean) => void>();
    vi.spyOn(orbRenderer, 'createSpeechIndicatorOrb').mockReturnValue({ setActive, dispose: vi.fn() });
  });
  afterEach(() => { cleanup(); vi.clearAllTimers(); });

  async function mount() {
    const view = render(SpeechIndicatorSurface);
    await settle();
    return () => view.container.querySelector('.command-feedback')?.textContent?.trim();
  }

  it('shows over a live recording, keeps the session, and clears itself', async () => {
    const line = await mount();
    await send({ status: 'recording', nonce: 7 });
    expect(setActive).toHaveBeenLastCalledWith(true);
    const transitions = setActive.mock.calls.length;
    await send({ status: 'recording', nonce: 7, command: busy });
    expect(line()).toMatch(/busy/i);
    await vi.advanceTimersByTimeAsync(2499);
    expect(line()).toMatch(/busy/i);
    await vi.advanceTimersByTimeAsync(2);
    await settle();
    expect(line()).toBe('');
    expect(setActive.mock.calls.length, 'the recording never stopped').toBe(transitions);
  });

  it.each(['idle', 'recording', 'transcribing'] as const)('shows with status %s', async (status) => {
    const line = await mount();
    await send({ status, nonce: status === 'idle' ? null : 7, command: busy });
    expect(line()).toMatch(/busy/i);
    expect(setActive).not.toHaveBeenCalledWith(true);
  });

  it('does not end a recording even when the notice names another status', async () => {
    await mount();
    await send({ status: 'recording', nonce: 7 });
    await send({ status: 'transcribing', nonce: 7, command: busy });
    expect(setActive).toHaveBeenLastCalledWith(true);
  });

  it('gives way to the next real transition', async () => {
    const line = await mount();
    await send({ status: 'recording', nonce: 7, command: busy });
    await send({ status: 'transcribing', nonce: 7 });
    expect(line()).toBe('');
  });

  it('a busy notice does not stand in for the session: the next plain frame still starts it', async () => {
    await mount();
    await send({ status: 'recording', nonce: 7, command: busy });
    expect(setActive).not.toHaveBeenCalledWith(true);
    await send({ status: 'recording', nonce: 7 });
    expect(setActive).toHaveBeenLastCalledWith(true);
  });

  it('an older first frame that arrives after a live transition does not supersede it', async () => {
    await mount();
    await send({ status: 'recording', nonce: 7 });
    expect(setActive).toHaveBeenLastCalledWith(true);
    const transitions = setActive.mock.calls.length;
    // The older first snapshot of the subscription (epoch 1, version 0) lands late: it must not end the recording.
    feed.pushRaw('speech-status', { kind: 'snapshot', epoch: 1, version: 0, payload: { status: 'idle', nonce: null } } as never, 'speech-indicator');
    await settle();
    expect(setActive).toHaveBeenLastCalledWith(true);
    expect(setActive.mock.calls.length, 'the recording never stopped').toBe(transitions);
  });

  it('a command that ended busy does end the session', async () => {
    const line = await mount();
    await send({ status: 'recording', nonce: 7 });
    await send({ status: 'commandDone', nonce: 7, command: busy });
    expect(line()).toMatch(/busy/i);
    expect(setActive).toHaveBeenLastCalledWith(false);
  });
});

describe('top-bar mic announcement', () => {
  beforeEach(() => {
    installFeed('top-bar', createMockIpc({
      capture_speech_paste_target: () => 41,
      start_speech_capture: () => ({ nonce: 7, status: 'recording' }),
      stop_speech_capture: () => ({ nonce: 7, status: 'transcribing' })
    }));
  });

  async function recording() {
    render(TopBarMicControl);
    await waitFor(() => expect(feed.ackCalls.some((ack) => ack.topic === 'speech-status')).toBe(true));
    await fireEvent.click(screen.getByRole('button', { name: 'Start recording and transcribe' }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Stop recording and transcribe' })).toBeTruthy());
    // Rust announces the session it just started.
    await send({ status: 'recording', nonce: 7 });
  }
  const announced = () => screen.getByRole('status').textContent;

  it.each([
    [{ kind: 'ran', label: 'Run Build' }, 'Voice command ran: Run Build'],
    [{ kind: 'denied', label: 'Run Build' }, 'Voice command not allowed. Voice changes are off in Settings.'],
    [{ kind: 'ambiguous' }, 'Voice command not understood: it matches more than one command'],
    [{ kind: 'noMatch' }, 'Voice command not understood'],
    [{ kind: 'busy' }, 'Voice command did not run: busy'],
    [{ kind: 'timeout' }, 'Voice command timed out'],
    [{ kind: 'error' }, 'Voice command failed']
  ] as Array<[VoiceFeedback, string]>)('%o is announced by kind and returns the mic to idle', async (command, text) => {
    await recording();
    await send({ status: 'commandDone', nonce: 7, command: { ...command, transcript: 'hunter2' } as never });
    expect(announced()).toBe(text);
    expect(document.body.innerHTML).not.toContain('hunter2');
    expect(screen.getByRole('button', { name: 'Start recording and transcribe' })).toBeTruthy();
  });

  it('an unknown or missing outcome stays neutral', async () => {
    await recording();
    await send({ status: 'commandDone', nonce: 7 });
    expect(announced()).toBe('Voice command ended');
  });

  it('a busy notice leaves the mic as it is, and the notice never reaches this window', async () => {
    await recording();
    const before = announced();
    const delivered = feed.ackCalls.length;
    await send({ status: 'transcribing', nonce: 7, command: busy });
    expect(screen.getByRole('button', { name: 'Stop recording and transcribe' })).toBeTruthy();
    expect(announced()).toBe(before);
    // The top bar's projection is the real session status (a repeat of what it showed): no busy text anywhere in its DOM.
    expect(real).toMatchObject({ status: 'recording' });
    expect(document.body.textContent).not.toMatch(/busy/i);
    expect(feed.ackCalls.length).toBeGreaterThanOrEqual(delivered);
  });
});
