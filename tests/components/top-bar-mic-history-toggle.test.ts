import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { pointerEvent } from '../support/topBarHarness';
import { tauriMocks } from './setup';
import TopBarMicControl from '../../src/components/TopBarMicControl.svelte';

// DISMISS-04 (fix #3, contract item 6). The speech-history flyout opens from the mic control's context menu
// (right-click, ContextMenu key, Shift+F10) and had NO toggle: the right-click press blurs the open panel, native
// hides it and emits `speech-history-panel:closed`, then the `contextmenu` event re-opens it. Contract: the mic
// control tracks the panel through that closed event; a context-menu gesture while open closes it
// (`hide_speech_history_panel`); a right-button pointerdown while open, or less than 300 ms after the closed event,
// closes it (if still open) and swallows the `contextmenu` that follows. Keyboard gestures are never swallowed.
const CLOSED = 'speech-history-panel:closed';
let ipc = createMockIpc();
let events = createMockEvents();
let feed: FakeStateFeed;

beforeEach(() => {
  ipc = createMockIpc({
    capture_speech_paste_target: () => 41,
    show_speech_history_panel: () => undefined,
    hide_speech_history_panel: () => undefined
  });
  events = createMockEvents();
  const tauri = tauriMocks();
  resetStateFeedsForTests();
  feed = createFakeStateFeed({ 'speech-status': { status: 'idle', nonce: null } });
  tauri.invoke.mockImplementation(feed.wrap(ipc.invoke as never, 'top-bar'));
  tauri.listen.mockImplementation(events.listen);
});
afterEach(() => { vi.useRealTimers(); });

const settle = (ms = 30) => new Promise((resolve) => setTimeout(resolve, ms));
const count = (command: string) => ipc.callsOf(command as never).length;
const mic = () => screen.getByRole('button', { name: 'Start recording and transcribe' });
async function mount() {
  render(TopBarMicControl);
  await waitFor(() => expect(feed.ackCalls.some((ack) => ack.topic === 'speech-status')).toBe(true));
  await settle(40);
}
const rightPress = () => mic().dispatchEvent(pointerEvent('pointerdown', { button: 2 }));
const contextMenu = () => fireEvent.contextMenu(mic());
const closedByNative = async () => { await events.emit(CLOSED); await settle(); };
async function openByRightClick() {
  rightPress();
  await contextMenu();
  await waitFor(() => expect(count('show_speech_history_panel')).toBe(1));
}

describe('speech history toggle from the mic control', () => {
  it('right-click on a closed mic opens the history panel anchored to the control', async () => {
    await mount();
    await openByRightClick();
    const request = (ipc.argsOf('show_speech_history_panel' as never)[0] as { request?: { anchorLeft: number } }).request
      ?? ipc.argsOf('show_speech_history_panel' as never)[0];
    expect(typeof (request as { anchorLeft: number }).anchorLeft).toBe('number');
    expect(count('hide_speech_history_panel')).toBe(0);
  });

  it('right-click while open closes it instead of opening it again', async () => {
    await mount();
    await openByRightClick();
    rightPress();
    await contextMenu();
    await waitFor(() => expect(count('hide_speech_history_panel')).toBeGreaterThanOrEqual(1));
    await settle(40);
    expect(count('show_speech_history_panel')).toBe(1);
  });

  it('press, native closed event, then contextmenu: the panel is not re-opened (the DISMISS-04 reproduction)', async () => {
    await mount();
    await openByRightClick();
    rightPress();
    await closedByNative();
    await contextMenu();
    await settle(40);
    expect(count('show_speech_history_panel'), 'show_speech_history_panel must not be invoked again').toBe(1);
  });

  it('reverse order: the closed event lands before the right-button press (<300 ms), contextmenu is swallowed', async () => {
    await mount();
    await openByRightClick();
    await closedByNative();
    rightPress();
    await contextMenu();
    await settle(40);
    expect(count('show_speech_history_panel')).toBe(1);
  });

  it('a right-click on a mic that closed long ago opens the panel again', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'performance'] });
    await mount();
    await openByRightClick();
    await closedByNative();
    vi.advanceTimersByTime(450);
    rightPress();
    await contextMenu();
    await waitFor(() => expect(count('show_speech_history_panel')).toBe(2));
  });

  it('the swallow is one-shot and expires: a later keyboard-opened context menu is not eaten', async () => {
    await mount();
    await openByRightClick();
    rightPress();
    await closedByNative();
    await contextMenu();
    await settle(30);
    expect(count('show_speech_history_panel')).toBe(1);
    // ContextMenu key (no pointer press) after the swallow was consumed.
    await fireEvent.keyDown(mic(), { key: 'ContextMenu' });
    await waitFor(() => expect(count('show_speech_history_panel')).toBe(2));
  });

  it('ContextMenu key on a closed mic opens the panel; again while open it closes', async () => {
    await mount();
    await fireEvent.keyDown(mic(), { key: 'ContextMenu' });
    await waitFor(() => expect(count('show_speech_history_panel')).toBe(1));
    await fireEvent.keyDown(mic(), { key: 'ContextMenu' });
    await waitFor(() => expect(count('hide_speech_history_panel')).toBeGreaterThanOrEqual(1));
    expect(count('show_speech_history_panel')).toBe(1);
  });

  it('Shift+F10 toggles like the ContextMenu key', async () => {
    await mount();
    await fireEvent.keyDown(mic(), { key: 'F10', shiftKey: true });
    await waitFor(() => expect(count('show_speech_history_panel')).toBe(1));
    await fireEvent.keyDown(mic(), { key: 'F10', shiftKey: true });
    await waitFor(() => expect(count('hide_speech_history_panel')).toBeGreaterThanOrEqual(1));
    expect(count('show_speech_history_panel')).toBe(1);
  });

  it('after the native closed event a keyboard open works again (keyboard is never swallowed)', async () => {
    await mount();
    await fireEvent.keyDown(mic(), { key: 'ContextMenu' });
    await waitFor(() => expect(count('show_speech_history_panel')).toBe(1));
    await closedByNative();
    await fireEvent.keyDown(mic(), { key: 'ContextMenu' });
    await waitFor(() => expect(count('show_speech_history_panel')).toBe(2));
  });

  it('a left click still starts dictation and never touches the history panel', async () => {
    ipc.on('start_speech_capture', (() => ({ nonce: 7, status: 'recording' })) as never);
    await mount();
    await openByRightClick();
    await fireEvent.click(mic(), { detail: 1 });
    await settle(40);
    expect(count('start_speech_capture')).toBe(1);
    expect(count('hide_speech_history_panel')).toBe(0);
  });
});
