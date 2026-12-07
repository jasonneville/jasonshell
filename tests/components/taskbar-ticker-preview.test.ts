import { fireEvent } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { win, type BottomBarEnv } from '../support/bottomBarHarness';
import { advance, mountBar, tile } from '../support/taskbarUxHarness';

// H9 of docs/audits/2026-12-04-taskbar-hover-click-ux-audit.md, through the real bar: while a tile's preview is
// connected or shown the preview already carries the full title, so the tile title must not scroll.
// The ticker engages on hover regardless of the preview before it shows (that is today's contract), so the invariant
// pinned here is "no animation is still running once the preview is connected, and none starts afterwards".
let env: BottomBarEnv;
const live = new Set<object>();
const animate = vi.fn((..._args: unknown[]) => {
  const handle = { cancel: () => { live.delete(handle); } };
  live.add(handle);
  return handle;
});

beforeEach(async () => {
  env = await mountBar([win('1', { processName: 'Alpha', title: 'A document title that is much longer than its tile' })]);
  live.clear(); animate.mockClear();
  Object.defineProperty(HTMLElement.prototype, 'animate', { configurable: true, value: animate });
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(function (this: HTMLElement) {
    return this.classList.contains('overflow-ticker') ? 100 : 0;
  });
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
    return new DOMRect(0, 0, this.classList.contains('overflow-ticker-text') ? 300 : 100, 20);
  });
  vi.useFakeTimers();
});
afterEach(() => { vi.useRealTimers(); delete (HTMLElement.prototype as { animate?: unknown }).animate; });

const moving = () => document.querySelectorAll('.overflow-ticker.moving').length;

it('harness check: a hovered, overflowing tile title animates while no preview is connected', async () => {
  await fireEvent.mouseEnter(tile(/^A document/));
  await advance(100);
  expect(live.size).toBe(1);
});

it('once the preview is connected no title animation is running, and none starts later', async () => {
  await fireEvent.mouseEnter(tile(/^A document/));
  await advance(180);
  expect(env.ipc.argsOf('show_task_window_preview')).toHaveLength(1);
  expect(tile(/^A document/).classList.contains('task-button-preview-connected')).toBe(true);
  await advance(800);
  expect(live.size).toBe(0);
  expect(moving()).toBe(0);
  // Focus while connected must not restart it either.
  tile(/^A document/).focus();
  await advance(800);
  expect(live.size).toBe(0);
  expect(moving()).toBe(0);
});
