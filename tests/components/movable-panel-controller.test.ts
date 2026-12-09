// MovablePanelController + chrome (src/ui/movablePanel/*): the renderer half of the movable, symmetric-resizable panels
// (mockup concept #1 "Whole header is the handle", engine L409-724 of docs/mockups/resizable-panel-move-symmetric-mockups.html).
// Pinned through a real host (tests/components/movable-panel-host.svelte) so the attachments, rails and chrome are exercised
// together. Seam assumptions (see the test report): `new MovablePanelController({ send, onSizeGesture })`, `applyPlaced(geometry)`,
// `{@attach controller.root}`, `{@attach controller.handle}`, `flush()`, `<MovablePanelChrome {controller}/>`,
// `<PanelGrabDots/>`, `<PanelStateChip {controller}/>`; state: view, moving, readout{segments,on}, chip{label,icon,flash}, announcement.
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from 'vitest';
import { MovablePanelController } from '../../src/ui/movablePanel/MovablePanelController.svelte';
import Host from './movable-panel-host.svelte';
import { createBridge, geometry, installFrames, key, nextPointer, pointer, stubPointerCapture, trimmed, type Bridge, type Geometry } from '../support/movablePanelHarness';

const MINUS = '−';
let frames: ReturnType<typeof installFrames>;
let bridge: Bridge;
let sizeGesture: Mock<(active: boolean) => void>;
let controller: MovablePanelController;
let onclose: Mock<() => void>;
let onclick: Mock<() => void>;
let ontab: Mock<() => void>;

function mount(placed: Geometry = geometry()) {
  bridge = createBridge(placed);
  sizeGesture = vi.fn<(active: boolean) => void>();
  controller = new MovablePanelController({ send: bridge.send, onSizeGesture: sizeGesture });
  controller.applyPlaced(placed);
  onclose = vi.fn<() => void>(); onclick = vi.fn<() => void>(); ontab = vi.fn<() => void>();
  return render(Host, { controller, onclose, onclick, ontab });
}
function remount(placed: Geometry) { controller.applyPlaced(geometry()); cleanup(); return mount(placed); }

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date'] });
  frames = installFrames();
  stubPointerCapture();
  mount();
});

// A gesture left open by a test would keep its window-level Escape listener alive; applyPlaced drops any gesture in progress.
afterEach(() => { controller.applyPlaced(geometry()); });

const root = () => screen.getByTestId('panel');
const header = () => screen.getByTestId('header');
const title = () => screen.getByTestId('title');
const rail = (dir: string) => document.querySelector<HTMLElement>(`.h.h-${dir}`)!;
const readout = () => trimmed(controller.readout.segments);
const lastRequest = () => bridge.requests.at(-1);
const advance = (ms: number) => vi.advanceTimersByTimeAsync(ms);

/** Press a target, then move by SCREEN deltas (client coordinates stay constant) and settle one frame per move. */
async function press(target: Element = header(), screenX = 500, screenY = 400) {
  const id = nextPointer();
  pointer('pointerdown', target, { screenX, screenY, pointerId: id });
  return {
    id,
    move: async (x: number, y = screenY) => { pointer('pointermove', target, { screenX: x, screenY: y, pointerId: id }); await frames.frame(); },
    up: async (x = screenX, y = screenY) => { pointer('pointerup', target, { screenX: x, screenY: y, pointerId: id }); await frames.frame(); await advance(0); },
    cancel: async () => { pointer('pointercancel', target, { pointerId: id }); await frames.frame(); },
    lost: async () => { target.dispatchEvent(Object.assign(new Event('lostpointercapture', { bubbles: true }), { pointerId: id })); await frames.frame(); await advance(0); }
  };
}

describe('wiring', () => {
  it('root attachment adds the panel classes and a programmatic tabindex; the handle adds .ph', () => {
    expect(root().classList.contains('js-movable-panel')).toBe(true);
    expect(root().classList.contains('grab-header')).toBe(true);
    expect(root().getAttribute('tabindex')).toBe('-1');
    expect(header().classList.contains('ph')).toBe(true);
  });

  it('renders five aria-hidden rails, a hidden readout and a polite atomic live region', () => {
    for (const dir of ['l', 'r', 'b', 'bl', 'br']) {
      expect(rail(dir).getAttribute('data-dir')).toBe(dir);
      expect(rail(dir).getAttribute('aria-hidden')).toBe('true');
    }
    expect(document.querySelectorAll('.h').length).toBe(5);
    expect(document.querySelector('.readout')!.getAttribute('aria-hidden')).toBe('true');
    const live = document.querySelector('.sr')!;
    expect(live.getAttribute('aria-live')).toBe('polite');
    expect(live.getAttribute('aria-atomic')).toBe('true');
  });

  it('the chrome is a sibling of the panel root, never inside it', () => {
    const chrome = rail('l').parentElement!;
    expect(root().contains(chrome)).toBe(false);
    expect(chrome.contains(root())).toBe(false);
  });

  it('grab dots are aria-hidden and first in the header; the state chip sits before the close button', () => {
    const dots = header().querySelector('.grab-dots')!;
    expect(dots.getAttribute('aria-hidden')).toBe('true');
    expect(header().firstElementChild).toBe(dots);
    const chip = header().querySelector('.chip.state')!;
    const close = screen.getByRole('button', { name: 'Close panel' });
    expect(chip.compareDocumentPosition(close) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('pressing the header focuses the panel root (so Alt reaches it) without scrolling', async () => {
    const focus = vi.spyOn(root(), 'focus');
    const gesture = await press(title());
    expect(focus).toHaveBeenCalledWith({ preventScroll: true });
    await gesture.up();
  });
});

describe('pointer move from the header', () => {
  it('3 px is a click (nothing moves, nothing is sent), 4 px starts a move', async () => {
    const small = await press(title());
    await small.move(503);
    expect(controller.moving).toBe(false);
    expect(root().classList.contains('moving')).toBe(false);
    await small.up(503);
    expect(bridge.requests).toEqual([]);

    const big = await press(title());
    await big.move(504);
    expect(controller.moving).toBe(true);
    expect(root().classList.contains('moving')).toBe(true);
    expect(lastRequest()).toEqual({ centerX: 504, width: 400, height: 300, commit: false });
    await big.up(504);
    expect(root().classList.contains('moving')).toBe(false);
  });

  it('only x counts: vertical travel never moves the panel or starts a move', async () => {
    const gesture = await press(title());
    await gesture.move(500, 900);
    expect(controller.moving).toBe(false);
    await gesture.move(510, 900);
    expect(lastRequest()).toEqual({ centerX: 510, width: 400, height: 300, commit: false });
    await gesture.up(510, 900);
  });

  it.each([
    ['a tab button', () => screen.getByRole('tab', { name: 'General' })],
    ['a role=tab span', () => screen.getByTestId('span-tab')],
    ['the close button', () => screen.getByRole('button', { name: 'Close panel' })],
    ['a [data-no-drag] element', () => screen.getByTestId('no-drag')],
    ['a role=slider element', () => screen.getByTestId('slider')]
  ])('%s never grabs the panel', async (_name, target) => {
    const gesture = await press(target());
    await gesture.move(560);
    await gesture.move(640);
    await gesture.up(640);
    expect(bridge.requests).toEqual([]);
    expect(controller.moving).toBe(false);
  });

  it('a press on interactive content keeps its default action; a header press prevents it', () => {
    const interactive = pointer('pointerdown', screen.getByRole('tab', { name: 'General' }), { screenX: 500, pointerId: nextPointer() });
    expect(interactive.defaultPrevented).toBe(false);
    const grab = pointer('pointerdown', title(), { screenX: 500, pointerId: nextPointer() });
    expect(grab.defaultPrevented).toBe(true);
  });

  it('clicks on header buttons still work', async () => {
    await fireEvent.click(screen.getByRole('button', { name: 'Close panel' }));
    expect(onclose).toHaveBeenCalledTimes(1);
    await fireEvent.click(screen.getByRole('tab', { name: 'General' }));
    expect(ontab).toHaveBeenCalledTimes(1);
  });

  it('uses SCREEN deltas: moving screenX with a constant clientX moves; moving clientX with a constant screenX does not', async () => {
    const reverse = await press(title());
    pointer('pointermove', title(), { screenX: 500, clientX: 240, pointerId: reverse.id });
    await frames.frame();
    expect(bridge.requests).toEqual([]);
    expect(controller.moving).toBe(false);
    await reverse.up(500);

    const real = await press(title());
    pointer('pointermove', title(), { screenX: 530, clientX: 10, pointerId: real.id });
    await frames.frame();
    expect(lastRequest()).toEqual({ centerX: 530, width: 400, height: 300, commit: false });
    await real.up(530);
  });

  it('ignores a secondary button', async () => {
    const id = nextPointer();
    pointer('pointerdown', title(), { screenX: 500, button: 2, pointerId: id });
    pointer('pointermove', title(), { screenX: 600, pointerId: id });
    await frames.frame();
    expect(bridge.requests).toEqual([]);
  });

  it('swallows the click the browser fires right after a started move, but not a sub-threshold click or later clicks', async () => {
    const small = await press(title());
    await small.move(502);
    pointer('pointerup', title(), { screenX: 502, pointerId: small.id });
    await fireEvent.click(title());
    expect(onclick).toHaveBeenCalledTimes(1);

    const gesture = await press(title());
    await gesture.move(560);
    pointer('pointerup', title(), { screenX: 560, pointerId: gesture.id });
    await fireEvent.click(title()); // dispatched in the same task as pointerup, before any timer
    expect(onclick).toHaveBeenCalledTimes(1);
    await fireEvent.click(title());
    expect(onclick).toHaveBeenCalledTimes(2);
  });

  it('the swallow does not outlive the gesture: a click long after a move is delivered', async () => {
    const gesture = await press(title());
    await gesture.move(560);
    await gesture.up(560);
    await advance(50);
    await fireEvent.click(title());
    expect(onclick).toHaveBeenCalledTimes(1);
  });

  it('a header double-click does nothing', async () => {
    await fireEvent.dblClick(header());
    await frames.frame();
    expect(bridge.requests).toEqual([]);
  });

  it('shows the live readout "x N · rel", a bold "edge" hit and amber data-hitx, and clears the hit on release', async () => {
    const gesture = await press(title());
    await gesture.move(504);
    expect(readout()).toEqual([{ t: 'text', v: 'x 504 · +4 from Mic' }]);
    expect(controller.readout.on).toBe(true);
    await gesture.move(100);
    expect(readout()).toEqual([{ t: 'text', v: `x 208 · ${MINUS}292 from Mic` }, { t: 'b', v: 'edge' }]);
    expect(root().getAttribute('data-hitx')).toBe('left');
    expect(lastRequest()).toMatchObject({ centerX: 208, commit: false });
    await gesture.up(100);
    expect(root().hasAttribute('data-hitx')).toBe(false);
  });

  it('the right wall reports "right" and clamps the centre 8 px inside', async () => {
    const gesture = await press(title());
    await gesture.move(1500);
    expect(root().getAttribute('data-hitx')).toBe('right');
    expect(lastRequest()).toMatchObject({ centerX: 792 });
    await gesture.up(1500);
  });

  it('the readout stays after release and fades 1.1 s later', async () => {
    const gesture = await press(title());
    await gesture.move(520);
    await gesture.up(520);
    expect(controller.readout.on).toBe(true);
    await advance(1099);
    expect(controller.readout.on).toBe(true);
    await advance(2);
    expect(controller.readout.on).toBe(false);
  });
});

describe('request pacing and commit', () => {
  it('coalesces moves to one request per animation frame, latest wins', async () => {
    const id = nextPointer();
    pointer('pointerdown', header(), { screenX: 500, pointerId: id });
    for (const x of [510, 520, 530, 540]) pointer('pointermove', header(), { screenX: x, pointerId: id });
    expect(bridge.requests).toEqual([]);
    await frames.frame();
    expect(bridge.live()).toEqual([{ centerX: 540, width: 400, height: 300, commit: false }]);
    await frames.frame();
    expect(bridge.requests).toHaveLength(1);
    pointer('pointerup', header(), { screenX: 540, pointerId: id });
    await frames.frame();
  });

  it('keeps one request in flight and sends only the newest centre when the reply arrives', async () => {
    const gesture = await press(title());
    await gesture.move(530);
    bridge.hold();
    await gesture.move(540);
    await gesture.move(550);
    await gesture.move(560);
    expect(bridge.live().map((request) => request.centerX)).toEqual([530, 540]);
    await bridge.release();
    await frames.frame();
    expect(bridge.live().map((request) => request.centerX)).toEqual([530, 540, 560]);
    await gesture.up(560);
  });

  it('release sends exactly one commit:true with the final geometry', async () => {
    const gesture = await press(title());
    await gesture.move(530);
    await gesture.move(560);
    await gesture.up(560);
    expect(bridge.commits()).toEqual([{ centerX: 560, width: 400, height: 300, commit: true }]);
    await gesture.up(560);
    expect(bridge.commits()).toHaveLength(1);
  });

  it('a commit requested while a request is in flight is queued, never dropped or downgraded', async () => {
    const gesture = await press(title());
    await gesture.move(530);
    bridge.hold();
    await gesture.move(570);
    await gesture.up(570);
    expect(bridge.commits()).toEqual([]);
    await bridge.release();
    await frames.frame();
    expect(bridge.commits()).toEqual([{ centerX: 570, width: 400, height: 300, commit: true }]);
  });

  it('a gesture that ends where it started sends no commit', async () => {
    const gesture = await press(title());
    await gesture.move(540);
    await gesture.move(500);
    await gesture.up(500);
    expect(bridge.commits()).toEqual([]);
  });

  it('a sub-threshold press-release sends nothing at all', async () => {
    const gesture = await press(title());
    await gesture.move(502);
    await gesture.up(502);
    await advance(2000);
    expect(bridge.requests).toEqual([]);
  });

  it('lostpointercapture without up or cancel finishes like pointerup (commit, no cancel)', async () => {
    const gesture = await press(title());
    await gesture.move(580);
    await gesture.lost();
    expect(bridge.commits()).toEqual([{ centerX: 580, width: 400, height: 300, commit: true }]);
    expect(controller.moving).toBe(false);
  });

  it('a rejected request does not wedge the gesture: later frames still send', async () => {
    cleanup();
    const inner = createBridge();
    const failing = vi.fn().mockRejectedValueOnce({ code: 'invalid', message: 'x' }).mockImplementation(inner.send);
    controller = new MovablePanelController({ send: failing });
    controller.applyPlaced(geometry());
    render(Host, { controller });
    const gesture = await press(title());
    await gesture.move(540);
    await gesture.move(560);
    await gesture.up(560);
    expect(inner.requests.at(-1)).toMatchObject({ centerX: 560 });
  });
});

describe('cancel', () => {
  it('Escape restores the start geometry with commit:false, reads "cancelled", sends no commit and never reaches a close handler', async () => {
    const windowClose = vi.fn(); const documentClose = vi.fn();
    window.addEventListener('keydown', windowClose); document.addEventListener('keydown', documentClose);
    const gesture = await press(title());
    await gesture.move(560);
    key(document.body, 'Escape');
    await frames.frame();
    expect(windowClose).not.toHaveBeenCalled();
    expect(documentClose).not.toHaveBeenCalled();
    expect(lastRequest()).toEqual({ centerX: 500, width: 400, height: 300, commit: false });
    expect(bridge.commits()).toEqual([]);
    expect(readout()).toEqual([{ t: 'text', v: 'cancelled' }]);
    expect(controller.moving).toBe(false);
    await gesture.up(560);
    expect(bridge.commits()).toEqual([]);
    window.removeEventListener('keydown', windowClose); document.removeEventListener('keydown', documentClose);
  });

  it('Escape passes through when nothing is being dragged (the surface close handler still runs)', () => {
    const windowClose = vi.fn();
    window.addEventListener('keydown', windowClose);
    key(document.body, 'Escape');
    expect(windowClose).toHaveBeenCalledTimes(1);
    window.removeEventListener('keydown', windowClose);
  });

  it('Escape after the gesture has ended also passes through', async () => {
    const windowClose = vi.fn();
    window.addEventListener('keydown', windowClose);
    const gesture = await press(title());
    await gesture.move(560);
    await gesture.up(560);
    key(document.body, 'Escape');
    expect(windowClose).toHaveBeenCalledTimes(1);
    window.removeEventListener('keydown', windowClose);
  });

  it('pointercancel behaves like Escape', async () => {
    const gesture = await press(title());
    await gesture.move(560);
    await gesture.cancel();
    expect(lastRequest()).toEqual({ centerX: 500, width: 400, height: 300, commit: false });
    expect(bridge.commits()).toEqual([]);
    expect(readout()).toEqual([{ t: 'text', v: 'cancelled' }]);
  });

  it('a cancelled resize restores the start size', async () => {
    const gesture = await press(rail('r'), 800, 300);
    await gesture.move(860, 300);
    expect(lastRequest()).toMatchObject({ width: 520 });
    key(document.body, 'Escape');
    await frames.frame();
    expect(lastRequest()).toEqual({ centerX: 500, width: 400, height: 300, commit: false });
    expect(bridge.commits()).toEqual([]);
    expect(readout()).toEqual([{ t: 'text', v: 'cancelled' }]);
  });
});

describe('symmetric rails', () => {
  it('pressing a rail starts a resize at once: held readout "W × H" + em centre, and sym-hover for l and r only', async () => {
    const gesture = await press(rail('r'), 800, 300);
    expect(readout()).toEqual([{ t: 'text', v: '400 × 300' }, { t: 'em', v: 'center 500' }]);
    expect(root().classList.contains('sym-hover')).toBe(true);
    expect(sizeGesture).toHaveBeenCalledWith(true);
    await gesture.up(800, 300);
    expect(root().classList.contains('sym-hover')).toBe(false);
    expect(sizeGesture).toHaveBeenLastCalledWith(false);

    const bottom = await press(rail('b'), 500, 300);
    expect(root().classList.contains('sym-hover')).toBe(false);
    await bottom.up(500, 300);
  });

  it.each([
    ['r', 850, 300, { width: 500, height: 300 }],
    ['l', 750, 300, { width: 500, height: 300 }],
    ['b', 800, 400, { width: 400, height: 400 }],
    ['bl', 750, 340, { width: 500, height: 340 }],
    ['br', 850, 340, { width: 500, height: 340 }]
  ])('%s rail resizes both edges around the centre', async (dir, x, y, expected) => {
    const gesture = await press(rail(dir), 800, 300);
    await gesture.move(x, y);
    expect(lastRequest()).toEqual({ centerX: 500, ...expected, commit: false });
    await gesture.up(x, y);
    expect(bridge.commits()).toEqual([{ centerX: 500, ...expected, commit: true }]);
    expect(readout()).toEqual([{ t: 'text', v: `${expected.width} × ${expected.height}` }, { t: 'em', v: 'center 500' }]);
  });

  it('inward drags narrow symmetrically and use screen deltas only', async () => {
    const gesture = await press(rail('r'), 800, 300);
    pointer('pointermove', rail('r'), { screenX: 770, clientX: 5, pointerId: gesture.id });
    await frames.frame();
    expect(lastRequest()).toEqual({ centerX: 500, width: 340, height: 300, commit: false });
    await gesture.up(770, 300);
  });

  it('flags max / min hits on the readout and as data-hitw / data-hith, and clears them on release', async () => {
    const wide = await press(rail('r'), 800, 300);
    await wide.move(1800, 300);
    expect(lastRequest()).toMatchObject({ width: 900, centerX: 500 });
    expect(readout()).toEqual([{ t: 'text', v: '900 × 300' }, { t: 'b', v: 'max' }, { t: 'em', v: 'center 500' }]);
    expect(root().getAttribute('data-hitw')).toBe('max');
    await wide.move(0, 300);
    expect(lastRequest()).toMatchObject({ width: 200 });
    expect(root().getAttribute('data-hitw')).toBe('min');
    await wide.up(0, 300);
    expect(root().hasAttribute('data-hitw')).toBe(false);

    const tall = await press(rail('b'), 500, 300);
    await tall.move(500, 1300);
    expect(root().getAttribute('data-hith')).toBe('max');
    expect(lastRequest()).toMatchObject({ height: 600 });
    await tall.move(500, 0);
    expect(root().getAttribute('data-hith')).toBe('min');
    await tall.up(500, 0);
    expect(root().hasAttribute('data-hith')).toBe(false);
  });

  it('a wall hit beats the maximum: the panel stops 8 px from the work-area edge and keeps its centre', async () => {
    remount(geometry({ centerX: 300, anchorCenterX: 300, dockCenterX: 300 }));
    const gesture = await press(rail('r'), 800, 300);
    await gesture.move(1100, 300);
    expect(lastRequest()).toEqual({ centerX: 300, width: 584, height: 300, commit: false });
    expect(root().getAttribute('data-hitw')).toBe('edge');
    expect(readout()).toEqual([{ t: 'text', v: '584 × 300' }, { t: 'b', v: 'edge' }, { t: 'em', v: 'center 300' }]);
    await gesture.up(1100, 300);
  });

  it('an Alt+press on a rail is ignored', async () => {
    const id = nextPointer();
    pointer('pointerdown', rail('r'), { screenX: 800, altKey: true, pointerId: id });
    pointer('pointermove', rail('r'), { screenX: 900, pointerId: id });
    await frames.frame();
    expect(bridge.requests).toEqual([]);
    expect(sizeGesture).not.toHaveBeenCalledWith(true);
  });

  it('the size-gesture hook fires around a rail drag and never for a move', async () => {
    const move = await press(title());
    await move.move(560);
    await move.up(560);
    expect(sizeGesture).not.toHaveBeenCalled();
    const resize = await press(rail('br'), 800, 300);
    await resize.move(850, 340);
    await resize.up(850, 340);
    expect(sizeGesture.mock.calls).toEqual([[true], [false]]);
  });

  it('a rail double-click resets to the Rust default size, commits at once and reads DEFAULT SIZE', async () => {
    remount(geometry({ centerX: 300, width: 500, height: 400, anchorCenterX: 300, dockCenterX: 300 }));
    await fireEvent.dblClick(rail('br'));
    await frames.frame();
    expect(bridge.commits()).toEqual([{ centerX: 300, width: 400, height: 300, commit: true }]);
    expect(readout()).toEqual([{ t: 'text', v: '400 × 300' }, { t: 'em', v: 'DEFAULT SIZE' }]);
    expect(controller.announcement).toBe('Width 400, height 300');
  });

  it('lostpointercapture ends a resize like pointerup', async () => {
    const gesture = await press(rail('r'), 800, 300);
    await gesture.move(850, 300);
    await gesture.lost();
    expect(bridge.commits()).toEqual([{ centerX: 500, width: 500, height: 300, commit: true }]);
    expect(sizeGesture).toHaveBeenLastCalledWith(false);
  });
});

describe('keyboard', () => {
  const tap = (name: string, init: { altKey?: boolean; shiftKey?: boolean } = {}, target: Element = root()) => key(target, name, init);

  it.each([
    ['Alt+Shift+ArrowRight moves +20', 'ArrowRight', { altKey: true, shiftKey: true }, { centerX: 520, width: 400, height: 300 }],
    ['Alt+Shift+ArrowLeft moves -20', 'ArrowLeft', { altKey: true, shiftKey: true }, { centerX: 480, width: 400, height: 300 }],
    ['Alt+ArrowRight widens both edges by 20', 'ArrowRight', { altKey: true }, { centerX: 500, width: 420, height: 300 }],
    ['Alt+ArrowLeft narrows both edges by 20', 'ArrowLeft', { altKey: true }, { centerX: 500, width: 380, height: 300 }],
    ['Alt+ArrowDown grows 20 taller', 'ArrowDown', { altKey: true }, { centerX: 500, width: 400, height: 320 }],
    ['Alt+ArrowUp makes it 20 shorter', 'ArrowUp', { altKey: true }, { centerX: 500, width: 400, height: 280 }]
  ])('%s', async (_name, name, init, expected) => {
    const event = tap(name, init);
    await frames.frame();
    expect(event.defaultPrevented).toBe(true);
    expect(lastRequest()).toEqual({ ...expected, commit: false });
  });

  it('the controller listens at window bubble: a handled key is prevented before any later listener sees it; unhandled keys are untouched', () => {
    const later = vi.fn((event: KeyboardEvent) => event.defaultPrevented);
    window.addEventListener('keydown', later);
    const handled = tap('ArrowRight', { altKey: true, shiftKey: true });
    expect(handled.defaultPrevented).toBe(true);
    // stopPropagation (not Immediate): a later window listener still runs, but sees it already prevented.
    expect(later).toHaveBeenCalledTimes(1);
    expect(later.mock.results[0].value).toBe(true);
    for (const [name, init] of [['ArrowRight', {}], ['ArrowUp', { altKey: true, shiftKey: true }], ['a', { altKey: true }], ['Home', {}]] as const) {
      const event = tap(name, init);
      expect(event.defaultPrevented, name + ' ' + JSON.stringify(init)).toBe(false);
    }
    expect(later).toHaveBeenCalledTimes(5);
    window.removeEventListener('keydown', later);
  });

  it('a key the panel already handled (defaultPrevented, or stopped before window) is ignored by the controller', async () => {
    const prevent = (event: Event) => event.preventDefault();
    root().addEventListener('keydown', prevent, { once: true });
    tap('ArrowRight', { altKey: true, shiftKey: true });
    const stop = (event: Event) => event.stopPropagation();
    root().addEventListener('keydown', stop, { once: true });
    tap('ArrowRight', { altKey: true });
    await frames.frame();
    await advance(1000);
    expect(bridge.requests).toEqual([]);
  });

  it('a burst ends in ONE commit 400 ms after the last key, with the final geometry, an announcement and a Saved flash', async () => {
    for (let i = 0; i < 3; i += 1) { tap('ArrowRight', { altKey: true, shiftKey: true }); await frames.frame(); await advance(100); }
    expect(bridge.commits()).toEqual([]);
    await advance(299);
    expect(bridge.commits()).toEqual([]);
    await advance(2);
    await frames.frame();
    expect(bridge.commits()).toEqual([{ centerX: 560, width: 400, height: 300, commit: true }]);
    expect(controller.announcement).toBe('Center 560, 60 right of Mic');
    expect(controller.chip).toMatchObject({ label: 'Saved', flash: true });
    await advance(5000);
    expect(bridge.commits()).toHaveLength(1);
  });

  it('every key restarts the 400 ms timer', async () => {
    tap('ArrowDown', { altKey: true }); await frames.frame();
    await advance(350);
    tap('ArrowDown', { altKey: true }); await frames.frame();
    await advance(350);
    expect(bridge.commits()).toEqual([]);
    await advance(60);
    await frames.frame();
    expect(bridge.commits()).toEqual([{ centerX: 500, width: 400, height: 340, commit: true }]);
    expect(controller.announcement).toBe('Width 400, height 340');
  });

  it('Alt+Home resets the size and commits now; it supersedes a pending key commit', async () => {
    tap('ArrowRight', { altKey: true }); await frames.frame();
    tap('Home', { altKey: true });
    await frames.frame();
    expect(bridge.commits()).toEqual([{ centerX: 500, width: 400, height: 300, commit: true }]);
    expect(readout()).toEqual([{ t: 'text', v: '400 × 300' }, { t: 'em', v: 'DEFAULT SIZE' }]);
    await advance(1000);
    expect(bridge.commits()).toHaveLength(1);
  });

  it('Alt+Shift+Home re-docks under the anchor and commits now', async () => {
    remount(geometry({ centerX: 300, docked: false }));
    tap('Home', { altKey: true, shiftKey: true });
    await frames.frame();
    expect(bridge.commits()).toEqual([{ centerX: 500, width: 400, height: 300, commit: true }]);
    expect(readout()).toEqual([{ t: 'em', v: 'DOCKED' }, { t: 'text', v: 'Mic' }]);
    expect(controller.announcement).toBe('Center 500, docked under Mic');
  });

  it('an announcement names the offset against the anchor: "N left of Mic"', async () => {
    tap('ArrowLeft', { altKey: true, shiftKey: true });
    await frames.frame();
    await advance(401);
    await frames.frame();
    expect(controller.announcement).toBe('Center 480, 20 left of Mic');
  });

  it('hit flags and the readout clear 900 ms after each key', async () => {
    remount(geometry({ centerX: 210, docked: false }));
    tap('ArrowLeft', { altKey: true, shiftKey: true });
    await frames.frame();
    expect(root().getAttribute('data-hitx')).toBe('left');
    expect(readout().at(-1)).toEqual({ t: 'b', v: 'edge' });
    await advance(899);
    expect(root().getAttribute('data-hitx')).toBe('left');
    await advance(2);
    expect(root().hasAttribute('data-hitx')).toBe(false);
    expect(controller.readout.on).toBe(false);
  });

  it.each([
    ['a text input', () => screen.getByLabelText('Name')],
    ['a textarea', () => screen.getByLabelText('Notes')],
    ['a contenteditable', () => screen.getByTestId('editable')],
    ['an xterm terminal input', () => screen.getByLabelText('Terminal input')]
  ])('keys typed into %s are ignored (not prevented, nothing sent)', async (_name, target) => {
    const move = tap('ArrowRight', { altKey: true, shiftKey: true }, target());
    const resize = tap('ArrowLeft', { altKey: true }, target());
    await frames.frame();
    await advance(1000);
    expect(move.defaultPrevented).toBe(false);
    expect(resize.defaultPrevented).toBe(false);
    expect(bridge.requests).toEqual([]);
  });

  it('keys are swallowed (prevented, no request) while a drag is in progress', async () => {
    const gesture = await press(title());
    await gesture.move(530);
    const before = bridge.requests.length;
    const event = tap('ArrowRight', { altKey: true, shiftKey: true });
    await frames.frame();
    expect(event.defaultPrevented).toBe(true);
    expect(bridge.requests).toHaveLength(before);
    await advance(1000);
    expect(bridge.commits()).toEqual([]);
    await gesture.up(530);
  });

  it('kbd-focus appears on Tab / Alt keydown and clears when focus leaves the panel', async () => {
    expect(root().classList.contains('kbd-focus')).toBe(false);
    await fireEvent.keyDown(root(), { key: 'Tab' });
    expect(root().classList.contains('kbd-focus')).toBe(true);
    root().dispatchEvent(new FocusEvent('focusout', { bubbles: true, relatedTarget: document.body }));
    expect(root().classList.contains('kbd-focus')).toBe(false);
    await fireEvent.keyDown(root(), { key: 'Alt', altKey: true });
    expect(root().classList.contains('kbd-focus')).toBe(true);
    root().dispatchEvent(new FocusEvent('focusout', { bubbles: true, relatedTarget: screen.getByLabelText('Name') }));
    expect(root().classList.contains('kbd-focus')).toBe(true);
  });
});

describe('flush', () => {
  it('flush() commits a pending key commit immediately (panel closing) and nothing fires later', async () => {
    key(root(), 'ArrowRight', { altKey: true, shiftKey: true });
    await frames.frame();
    expect(bridge.commits()).toEqual([]);
    controller.flush();
    await frames.frame();
    await advance(0);
    expect(bridge.commits()).toEqual([{ centerX: 520, width: 400, height: 300, commit: true }]);
    await advance(2000);
    expect(bridge.commits()).toHaveLength(1);
  });

  it('flush() with nothing pending sends nothing', async () => {
    controller.flush();
    await frames.frame();
    expect(bridge.requests).toEqual([]);
  });
});

describe('state chip', () => {
  const chip = () => document.querySelector('.chip.state')!;
  const DISK = 'M1.5 1.5h5.5l1.5 1.5v5.5h-7z M3 1.5v2.5h3.5V1.5';

  it('Default when docked at the default size: text only, no disk icon', () => {
    expect(controller.chip).toMatchObject({ label: 'Default', icon: false, flash: false });
    expect(chip().textContent?.trim()).toBe('Default');
    expect(chip().querySelector('svg')).toBeNull();
  });

  it('Adjusted for a restored position that Rust had to move; the disk icon path is the mockup one', async () => {
    controller.applyPlaced(geometry({ centerX: 240, docked: false, adjusted: true }));
    await advance(0);
    expect(controller.chip).toMatchObject({ label: 'Adjusted', icon: true });
    expect(chip().textContent?.trim()).toBe('Adjusted');
    expect(chip().querySelector('svg path')!.getAttribute('d')).toBe(DISK);
  });

  it('Moved · x N after a move, Saved flashes for 1.1 s then settles, Default after a re-dock, Remembered at another size', async () => {
    const gesture = await press(title());
    await gesture.move(560);
    await gesture.up(560);
    expect(controller.chip).toMatchObject({ label: 'Saved', icon: true, flash: true });
    expect(chip().classList.contains('flash')).toBe(true);
    await advance(1099);
    expect(controller.chip.label).toBe('Saved');
    await advance(2);
    expect(controller.chip).toMatchObject({ label: 'Moved · x 560', flash: false });
    expect(chip().classList.contains('flash')).toBe(false);

    key(root(), 'Home', { altKey: true, shiftKey: true });
    await frames.frame();
    await advance(1102);
    expect(controller.chip.label).toBe('Default');
    key(root(), 'ArrowRight', { altKey: true });
    await frames.frame();
    await advance(401 + 1102);
    await frames.frame();
    expect(controller.chip).toMatchObject({ label: 'Remembered', icon: true });
  });

  it('applyPlaced replaces the view and the adjusted flag (a reopen)', () => {
    controller.applyPlaced(geometry({ centerX: 650, width: 480, docked: false, adjusted: false }));
    expect(controller.view).toMatchObject({ centerX: 650, width: 480, height: 300 });
    expect(controller.chip.label).toBe('Moved · x 650');
  });
});

describe('chrome', () => {
  it('the live region carries the announcement text', async () => {
    key(root(), 'ArrowDown', { altKey: true });
    await frames.frame();
    await advance(401);
    await frames.frame();
    expect(document.querySelector('.sr')!.textContent).toBe('Width 400, height 320');
  });

  it('the readout renders bold and emphasised segments and toggles .on', async () => {
    const gesture = await press(rail('r'), 800, 300);
    await gesture.move(1800, 300);
    const out = document.querySelector('.readout')!;
    expect(out.classList.contains('on')).toBe(true);
    expect(out.querySelector('b')?.textContent).toBe('max');
    expect(out.querySelector('em')?.textContent).toBe('center 500');
    expect(out.textContent).toContain('900 × 300');
    await gesture.up(1800, 300);
    await advance(1102);
    expect(out.classList.contains('on')).toBe(false);
  });
});
