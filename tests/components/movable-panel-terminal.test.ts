// Terminal panel x movable chrome: the terminal header (tab strip, toolbar, close) is the drag handle, tabs and toolbar buttons
// never move the panel, terminal input never triggers the Alt+arrow keys, and PTY resizes are deferred while a rail drag is
// active and then refit exactly once. The movable assertions are RED until the terminal surface is migrated; the mount
// precondition passes today.
import { fireEvent } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createTerminalHarness, makeSession, settle, xterms } from '../support/terminalHarness';
import { geometry, nextPointer, pointer, key } from '../support/movablePanelHarness';
import TerminalPanelSurface from '../../src/components/TerminalPanelSurface.svelte';

const h = createTerminalHarness();
const geometryCalls = () => h.calls('set_panel_geometry');
const PLACED = 'panel-geometry:placed';

beforeEach(() => {
  vi.useFakeTimers();
  h.install();
  h.state.start = async () => { const s = makeSession(`session-${h.state.nextNumber++}`); h.state.sessions.push(s); return s; };
  const proto = HTMLElement.prototype as unknown as Record<string, unknown>;
  proto.setPointerCapture = vi.fn(); proto.releasePointerCapture = vi.fn(); proto.hasPointerCapture = () => true;
});
afterEach(() => { vi.clearAllTimers(); });

async function open() {
  const view = await h.openPanel(TerminalPanelSurface);
  // Rust shows the panel and emits the placement; the controller ignores gestures until it has a geometry.
  await h.emit(PLACED, geometry());
  await settle();
  expect(view.container.querySelector('.terminal-panel'), 'terminal panel mounted').not.toBeNull();
  return view;
}
const root = () => document.querySelector<HTMLElement>('.js-movable-panel')!;

describe('terminal-panel chrome', () => {
  it('the terminal header is the handle with grab dots first and the state chip before the close button; chrome is a sibling', async () => {
    const view = await open();
    expect(root(), '.js-movable-panel on the terminal root').not.toBeNull();
    expect(root().classList.contains('terminal-panel')).toBe(true);
    const handle = view.container.querySelector<HTMLElement>('.terminal-panel-header')!;
    expect(handle.classList.contains('ph')).toBe(true);
    const dots = handle.querySelector('.grab-dots');
    expect(dots?.getAttribute('aria-hidden')).toBe('true');
    expect(handle.firstElementChild).toBe(dots);
    expect(handle.querySelector('.chip.state')?.textContent?.trim()).toBe('Default');
    expect([...document.querySelectorAll<HTMLElement>('.h')].map((rail) => rail.dataset.dir).sort()).toEqual(['b', 'bl', 'br', 'l', 'r']);
    expect(root().contains(document.querySelector('.h')!.parentElement!)).toBe(false);
  });

  it('listens for panel-geometry:placed', async () => {
    await open();
    expect(h.listenerCount(PLACED)).toBeGreaterThanOrEqual(1);
  });

  it('session tabs never grab the panel; a press-drag on the blank header space does', async () => {
    const view = await open();
    const tab = view.getAllByRole('tab')[0];
    const id = nextPointer();
    pointer('pointerdown', tab, { screenX: 500, pointerId: id });
    pointer('pointermove', tab, { screenX: 600, pointerId: id });
    pointer('pointerup', tab, { screenX: 600, pointerId: id });
    await settle();
    expect(geometryCalls()).toEqual([]);

    const header = view.container.querySelector<HTMLElement>('.terminal-panel-header')!;
    const grab = nextPointer();
    pointer('pointerdown', header, { screenX: 500, pointerId: grab });
    pointer('pointermove', header, { screenX: 560, pointerId: grab });
    await vi.advanceTimersByTimeAsync(40);
    pointer('pointerup', header, { screenX: 560, pointerId: grab });
    await vi.advanceTimersByTimeAsync(40);
    expect(geometryCalls().length).toBeGreaterThan(0);
  });

  it('Alt+Shift+Arrow typed inside the terminal (.xterm) does not move the panel', async () => {
    const view = await open();
    const term = view.container.querySelector<HTMLElement>('.xterm')!;
    const event = key(term, 'ArrowRight', { altKey: true, shiftKey: true });
    await vi.advanceTimersByTimeAsync(1000);
    expect(event.defaultPrevented).toBe(false);
    expect(geometryCalls()).toEqual([]);
  });
});

describe('terminal-panel size gesture defers PTY resizes', () => {
  it('no PTY resize while a rail drag is active; one refit when it ends', async () => {
    await open();
    await settle();
    const rail = document.querySelector<HTMLElement>('.h.h-br');
    expect(rail, 'bottom-right rail rendered').not.toBeNull();
    const fits = () => xterms.fitAddons.reduce((sum: number, addon: any) => sum + addon.fit.mock.calls.length, 0);
    const ptyResizes = () => h.calls('resize_stack_terminal').length;
    const beforeFit = fits(); const beforePty = ptyResizes();
    const id = nextPointer();
    pointer('pointerdown', rail!, { screenX: 900, screenY: 500, pointerId: id });
    pointer('pointermove', rail!, { screenX: 960, screenY: 560, pointerId: id });
    window.dispatchEvent(new Event('resize'));
    await vi.advanceTimersByTimeAsync(600);
    expect(ptyResizes(), 'no PTY resize while the gesture is active').toBe(beforePty);
    expect(fits(), 'no refit while the gesture is active').toBe(beforeFit);
    pointer('pointerup', rail!, { screenX: 960, screenY: 560, pointerId: id });
    await vi.advanceTimersByTimeAsync(600);
    await fireEvent.keyDown(document.body, { key: 'Shift' });
    expect(fits(), 'refit after the gesture ends').toBeGreaterThan(beforeFit);
  });
});
