// Shared helpers for the taskbar hover/click UX contract tests (docs/audits/2026-12-04-taskbar-hover-click-ux-audit.md).
// Mocked IPC only: no native shell, no HWNDs. Timing tests switch to fake timers AFTER mounting (the state feed and the
// first render need real timers) and drive hover with `mouseEnter`/`mouseLeave`, exactly like the existing bar tests.
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { expect, vi } from 'vitest';
import BottomBar from '../../src/components/BottomBar.svelte';
import { installBottomBarEnv, type BottomBarEnv, type Launcher, type TaskWindow } from './bottomBarHarness';

export async function mountBar(windows: TaskWindow[], options: { launchers?: Launcher[] } = {}): Promise<BottomBarEnv> {
  const env = installBottomBarEnv({ windows, ...options });
  // jsdom has no CSS.escape (WebView2 does); the strip and gallery look capsules up through it.
  if (typeof (globalThis as { CSS?: unknown }).CSS === 'undefined' || typeof CSS.escape !== 'function') {
    vi.stubGlobal('CSS', { escape: (value: string) => value });
  }
  render(BottomBar);
  await waitFor(() => expect(env.feed.subscribers('taskbar-windows').map((sub) => sub.label)).toEqual(['bottom-bar']));
  await waitFor(() => expect(env.feed.subscribers('taskbar-launchers').map((sub) => sub.label)).toEqual(['bottom-bar']));
  await waitFor(() => expect(env.feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
  await new Promise((resolve) => setTimeout(resolve, 20));
  env.ipc.reset();
  return env;
}

/** A tile by the start of its accessible name: the name may gain state words ("Doc A, minimized"), the title leads. */
export const tile = (name: RegExp | string) => screen.getByRole('button', {
  name: typeof name === 'string' ? new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}`) : name
});
export const groupLabels = () => screen.getAllByRole('group').map((element) => element.getAttribute('aria-label'));
export const count = (env: BottomBarEnv, command: string) => env.ipc.callsOf(command as never).length;
export const settle = (ms = 20) => new Promise((resolve) => setTimeout(resolve, ms));

/** Advance fake time and flush the promise chains the timers start (mock IPC resolves through microtasks). */
export const advance = (ms: number) => vi.advanceTimersByTimeAsync(ms);

/** A pointer event with modifiers (the shared `pointerEvent` helper has none). jsdom lacks PointerEvent. */
export function pointer(type: string, init: { x?: number; button?: number; shiftKey?: boolean; pointerId?: number } = {}) {
  const event = new MouseEvent(type, {
    bubbles: true, cancelable: true, clientX: init.x ?? 10, clientY: 0, button: init.button ?? 0, shiftKey: init.shiftKey ?? false
  });
  Object.defineProperties(event, { pointerId: { value: init.pointerId ?? 1 }, isPrimary: { value: true } });
  return event;
}

/** The full sequence a real mouse press-release produces on a tile (capture keeps `click` off the tile in WebView2 too). */
export async function pressRelease(target: Element, init: { button?: number; shiftKey?: boolean; click?: boolean } = {}) {
  const { click = true, ...rest } = init;
  await fireEvent(target, pointer('pointerdown', rest));
  await fireEvent(target, pointer('pointerup', rest));
  if (click) await fireEvent.click(target, { detail: 1, button: rest.button ?? 0, shiftKey: rest.shiftKey ?? false });
}

export const deferred = <T = void>() => {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
};

export type Deferred<T = void> = ReturnType<typeof deferred<T>>;
