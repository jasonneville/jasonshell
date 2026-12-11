import { describe, expect, it, vi } from 'vitest';
import { createLauncherPressGuard } from '../../src/lib/launcherPress';
import { pointerEvent } from '../support/topBarHarness';

// Contract of src/lib/launcherPress.ts (fix #3, item 1):
//   createLauncherPressGuard({ isOpen: () => boolean, close: () => void, now: () => number })
//     -> { pointerdown(event: PointerEvent): void, pointerup(event: PointerEvent): void, markClosed(): void, consumeClick(event: MouseEvent): boolean }
//  * pointerdown: only a primary-button, isPrimary press counts. If `isOpen()` it calls `close()` once. If the
//    launcher is open, or `markClosed()` was called less than 300 ms before (by `now()`), the NEXT pointer click is
//    armed for swallowing. Every pointerdown first clears any earlier arming.
//  * markClosed(): the renderer saw the panel close (native closed event); remembers `now()`.
//  * consumeClick: true (and disarms) for an armed click with `detail > 0` that arrives within 1000 ms of the press;
//    `detail === 0` (keyboard / assistive click) is never swallowed; expired or unarmed -> false.
//  * pointerup: same button filter; the 1000 ms swallow window is measured from the pointerup of the arming press,
//    so a press held for a long time is still swallowed.
const click = (detail: number) => new MouseEvent('click', { bubbles: true, cancelable: true, detail });

function make(open = false) {
  let clock = 10_000;
  const state = { open };
  const close = vi.fn(() => { state.open = false; });
  const guard = createLauncherPressGuard({ isOpen: () => state.open, close, now: () => clock });
  return { guard, close, state, advance: (ms: number) => { clock += ms; } };
}

describe('createLauncherPressGuard', () => {
  it('a press on an open launcher closes it once and swallows the click that follows', () => {
    const { guard, close } = make(true);
    guard.pointerdown(pointerEvent('pointerdown') as PointerEvent);
    expect(close).toHaveBeenCalledTimes(1);
    expect(guard.consumeClick(click(1))).toBe(true);
    expect(guard.consumeClick(click(1)), 'one-shot').toBe(false);
  });

  it('the closed event before the press (<300 ms): no second close, the click is still swallowed', () => {
    const { guard, close, advance } = make(false);
    guard.markClosed();
    advance(120);
    guard.pointerdown(pointerEvent('pointerdown') as PointerEvent);
    expect(close).not.toHaveBeenCalled();
    expect(guard.consumeClick(click(1))).toBe(true);
  });

  it('the closed event after the press: still armed by the press', () => {
    const { guard, state } = make(true);
    guard.pointerdown(pointerEvent('pointerdown') as PointerEvent);
    state.open = false;
    guard.markClosed();
    expect(guard.consumeClick(click(1))).toBe(true);
  });

  it('a closed event older than 300 ms does not arm a press', () => {
    const { guard, advance } = make(false);
    guard.markClosed();
    advance(300);
    guard.pointerdown(pointerEvent('pointerdown') as PointerEvent);
    expect(guard.consumeClick(click(1))).toBe(false);
  });

  it('a press on a long-closed launcher neither closes nor swallows', () => {
    const { guard, close } = make(false);
    guard.pointerdown(pointerEvent('pointerdown') as PointerEvent);
    expect(close).not.toHaveBeenCalled();
    expect(guard.consumeClick(click(1))).toBe(false);
  });

  it('keyboard and assistive clicks (detail 0) are never swallowed', () => {
    const { guard } = make(true);
    guard.pointerdown(pointerEvent('pointerdown') as PointerEvent);
    expect(guard.consumeClick(click(0))).toBe(false);
  });

  it('the arming expires about a second after the release and can never stick', () => {
    const { guard, advance } = make(true);
    guard.pointerdown(pointerEvent('pointerdown') as PointerEvent);
    guard.pointerup(pointerEvent('pointerup') as PointerEvent);
    advance(1_500);
    expect(guard.consumeClick(click(1))).toBe(false);
  });

  it('a press held longer than the window is still swallowed: expiry counts from the pointerup', () => {
    const { guard, advance } = make(true);
    guard.pointerdown(pointerEvent('pointerdown') as PointerEvent);
    advance(1_500);
    guard.pointerup(pointerEvent('pointerup') as PointerEvent);
    advance(20);
    expect(guard.consumeClick(click(1))).toBe(true);
  });

  it('the next pointerdown clears an earlier arming', () => {
    const { guard, state } = make(true);
    guard.pointerdown(pointerEvent('pointerdown') as PointerEvent);
    state.open = false;
    // No click ever came; a second press on the now long-closed launcher is a normal one.
    // (markClosed was never called, so nothing re-arms it.)
    guard.pointerdown(pointerEvent('pointerdown') as PointerEvent);
    expect(guard.consumeClick(click(1))).toBe(false);
  });

  it('ignores a non-primary button or a non-primary pointer', () => {
    const { guard, close } = make(true);
    guard.pointerdown(pointerEvent('pointerdown', { button: 2 }) as PointerEvent);
    guard.pointerdown(pointerEvent('pointerdown', { isPrimary: false }) as PointerEvent);
    expect(close).not.toHaveBeenCalled();
    expect(guard.consumeClick(click(1))).toBe(false);
  });
});
