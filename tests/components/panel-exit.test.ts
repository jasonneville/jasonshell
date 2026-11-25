// Tier 3 item 6 (H) RED component tests: the renderer half of the closing-motion protocol.
// Contract (item6-contract.md): `panelExit()` attachment from src/ui. Rust emits `surface:closing {nonce, reason, maxMs}` to the
// window; the renderer goes inert at once, plays an exit of at most 140 ms and acks with `surface_closed_ack {nonce}` exactly once.
// `surface:closing-cancelled {nonce}`, a visibility change to visible, or unmount restores the panel. Native hide is not covered here.
import { render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import PanelExitHost from './fixtures/panel-exit-host.svelte';
import { tauriMocks } from './setup';

type Handler = (event: { payload: unknown }) => void;
const CLOSING = 'surface:closing';
const CANCELLED = 'surface:closing-cancelled';

interface FakeAnimation { finished: Promise<unknown>; cancel: ReturnType<typeof vi.fn>; finish(): void }
let handlers: Map<string, Handler>;
let animations: FakeAnimation[];
let animateCalls: { keyframes: Keyframe[]; options: KeyframeAnimationOptions }[];
let reduced = false;
let forcedColors = false;

function installAnimate(autoFinish: boolean) {
  Object.defineProperty(HTMLElement.prototype, 'animate', {
    configurable: true,
    value(keyframes: Keyframe[], options: KeyframeAnimationOptions) {
      let finish!: () => void;
      const finished = new Promise<unknown>((resolve) => { finish = () => resolve(undefined); });
      const animation: FakeAnimation = { finished, cancel: vi.fn(), finish };
      animations.push(animation);
      animateCalls.push({ keyframes, options });
      if (autoFinish) finish();
      return animation;
    }
  });
}

const acks = () => tauriMocks().invoke.mock.calls.filter(([command]) => command === 'surface_closed_ack');
const flush = async () => { for (let i = 0; i < 10; i += 1) await Promise.resolve(); };

async function mount() {
  const view = render(PanelExitHost);
  await flush();
  return { view, dialog: screen.getByRole('dialog', { name: 'Exit host', hidden: true }) };
}
const send = (name: string, payload: unknown) => handlers.get(name)?.({ payload });

beforeEach(() => {
  handlers = new Map();
  animations = [];
  animateCalls = [];
  reduced = false;
  forcedColors = false;
  tauriMocks().listen.mockImplementation(async (name: string, handler: Handler) => { handlers.set(name, handler); return vi.fn(); });
  tauriMocks().invoke.mockImplementation(async () => undefined);
  vi.stubGlobal('matchMedia', (media: string) => Object.assign(new EventTarget(), { matches: (reduced && media.includes('reduce')) || (forcedColors && media.includes('forced-colors')), media, addListener() {}, removeListener() {} }));
  installAnimate(true);
});
afterEach(() => { Reflect.deleteProperty(HTMLElement.prototype, 'animate'); });

describe('panelExit', () => {
  it('subscribes to both protocol events on mount', async () => {
    await mount();
    expect([...handlers.keys()]).toEqual(expect.arrayContaining([CLOSING, CANCELLED]));
  });

  it('goes inert immediately, plays a <=140ms opacity/transform exit and acks the nonce once', async () => {
    installAnimate(false);
    const { dialog } = await mount();
    send(CLOSING, { nonce: 7, reason: 'escape', maxMs: 140 });
    expect(dialog.hasAttribute('inert')).toBe(true);
    expect(dialog.getAttribute('aria-hidden')).toBe('true');
    expect(animateCalls).toHaveLength(1);
    const { keyframes, options } = animateCalls[0];
    expect(Number(options.duration)).toBeLessThanOrEqual(140);
    expect(Number(options.duration)).toBeGreaterThan(0);
    const animated = new Set(keyframes.flatMap((frame) => Object.keys(frame)).filter((key) => key !== 'offset' && key !== 'easing' && key !== 'composite'));
    expect([...animated].every((key) => key === 'opacity' || key === 'transform')).toBe(true);
    expect(acks()).toHaveLength(0);
    animations[0].finish();
    await flush();
    expect(acks()).toEqual([['surface_closed_ack', { nonce: 7 }]]);
    send(CLOSING, { nonce: 7, reason: 'escape', maxMs: 140 });
    await flush();
    expect(acks()).toHaveLength(1);
  });

  it('clamps the duration to the maxMs Rust sent and never exceeds 140', async () => {
    installAnimate(false);
    await mount();
    send(CLOSING, { nonce: 1, reason: 'closeButton', maxMs: 60 });
    expect(Number(animateCalls[0].options.duration)).toBeLessThanOrEqual(60);
    send(CANCELLED, { nonce: 1 });
    send(CLOSING, { nonce: 2, reason: 'closeButton', maxMs: 5000 });
    expect(Number(animateCalls[1].options.duration)).toBeLessThanOrEqual(140);
  });

  it('acks at once under reduced motion without animating', async () => {
    reduced = true;
    await mount();
    send(CLOSING, { nonce: 3, reason: 'toggleOff', maxMs: 140 });
    await flush();
    expect(animateCalls).toHaveLength(0);
    expect(acks()).toEqual([['surface_closed_ack', { nonce: 3 }]]);
  });

  it('acks at once when the Web Animations API is unavailable', async () => {
    Reflect.deleteProperty(HTMLElement.prototype, 'animate');
    await mount();
    send(CLOSING, { nonce: 4, reason: 'escape', maxMs: 140 });
    await flush();
    expect(acks()).toEqual([['surface_closed_ack', { nonce: 4 }]]);
  });

  it('acks from the fallback timer when the animation never finishes', async () => {
    vi.useFakeTimers();
    installAnimate(false);
    await mount();
    send(CLOSING, { nonce: 5, reason: 'focusLoss', maxMs: 140 });
    await vi.advanceTimersByTimeAsync(139);
    expect(acks()).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(40);
    expect(acks()).toEqual([['surface_closed_ack', { nonce: 5 }]]);
  });

  it('a matching cancel restores the panel, stops the animation and never acks', async () => {
    vi.useFakeTimers();
    installAnimate(false);
    const { dialog } = await mount();
    send(CLOSING, { nonce: 8, reason: 'focusLoss', maxMs: 140 });
    send(CANCELLED, { nonce: 8 });
    expect(animations[0].cancel).toHaveBeenCalled();
    expect(dialog.hasAttribute('inert')).toBe(false);
    expect(dialog.hasAttribute('aria-hidden')).toBe(false);
    await vi.advanceTimersByTimeAsync(400);
    expect(acks()).toHaveLength(0);
  });

  it('a cancel for another nonce is ignored', async () => {
    installAnimate(false);
    const { dialog } = await mount();
    send(CLOSING, { nonce: 9, reason: 'escape', maxMs: 140 });
    send(CANCELLED, { nonce: 99 });
    expect(dialog.hasAttribute('inert')).toBe(true);
    expect(animations[0].cancel).not.toHaveBeenCalled();
  });

  it('after a cancel the next closing acks its own nonce', async () => {
    installAnimate(false);
    await mount();
    send(CLOSING, { nonce: 10, reason: 'focusLoss', maxMs: 140 });
    send(CANCELLED, { nonce: 10 });
    send(CLOSING, { nonce: 11, reason: 'escape', maxMs: 140 });
    animations.at(-1)!.finish();
    await flush();
    expect(acks()).toEqual([['surface_closed_ack', { nonce: 11 }]]);
  });

  it('becoming visible again clears a finished exit so a reopened window is never invisible or inert', async () => {
    const { dialog } = await mount();
    send(CLOSING, { nonce: 12, reason: 'escape', maxMs: 140 });
    await flush();
    expect(acks()).toHaveLength(1);
    Object.defineProperty(document, 'hidden', { configurable: true, get: () => false });
    document.dispatchEvent(new Event('visibilitychange'));
    expect(dialog.hasAttribute('inert')).toBe(false);
    expect(dialog.hasAttribute('aria-hidden')).toBe(false);
    Reflect.deleteProperty(document, 'hidden');
  });

  it.each([
    ['no nonce', { reason: 'escape', maxMs: 140 }],
    ['non-numeric nonce', { nonce: 'x', reason: 'escape', maxMs: 140 }],
    ['unsafe nonce', { nonce: 2 ** 60, reason: 'escape', maxMs: 140 }],
    ['negative nonce', { nonce: -1, reason: 'escape', maxMs: 140 }],
    ['null payload', null]
  ])('ignores an invalid payload (%s): Rust timeout covers it', async (_name, payload) => {
    const { dialog } = await mount();
    send(CLOSING, payload);
    await flush();
    expect(acks()).toHaveLength(0);
    expect(dialog.hasAttribute('inert')).toBe(false);
  });

  it('survives a rejected ack without an unhandled rejection', async () => {
    tauriMocks().invoke.mockImplementation(async (command: string) => { if (command === 'surface_closed_ack') throw new Error('window gone'); });
    const unhandled = vi.fn();
    process.on('unhandledRejection', unhandled);
    await mount();
    send(CLOSING, { nonce: 13, reason: 'escape', maxMs: 140 });
    await flush();
    await new Promise((resolve) => setTimeout(resolve, 0));
    process.off('unhandledRejection', unhandled);
    expect(unhandled).not.toHaveBeenCalled();
  });

  it('forced colors play no motion: the ack is immediate and nothing animates', async () => {
    forcedColors = true;
    await mount();
    send(CLOSING, { nonce: 15, reason: 'escape', maxMs: 140 });
    await flush();
    expect(animateCalls).toHaveLength(0);
    expect(acks()).toEqual([['surface_closed_ack', { nonce: 15 }]]);
  });

  it('a panel that stays visible after its ack is restored within 600 ms (stuck-panel guard)', async () => {
    vi.useFakeTimers();
    const { dialog } = await mount();
    send(CLOSING, { nonce: 16, reason: 'escape', maxMs: 140 });
    await vi.advanceTimersByTimeAsync(20);
    expect(acks()).toHaveLength(1);
    expect(dialog.hasAttribute('inert')).toBe(true);
    await vi.advanceTimersByTimeAsync(560);
    expect(dialog.hasAttribute('inert')).toBe(true);
    await vi.advanceTimersByTimeAsync(60);
    expect(dialog.hasAttribute('inert')).toBe(false);
    expect(dialog.hasAttribute('aria-hidden')).toBe(false);
  });

  it('the guard does not restore a panel whose document really became hidden', async () => {
    vi.useFakeTimers();
    const { dialog } = await mount();
    send(CLOSING, { nonce: 17, reason: 'escape', maxMs: 140 });
    await vi.advanceTimersByTimeAsync(20);
    Object.defineProperty(document, 'hidden', { configurable: true, get: () => true });
    document.dispatchEvent(new Event('visibilitychange'));
    await vi.advanceTimersByTimeAsync(2000);
    Reflect.deleteProperty(document, 'hidden');
    expect(acks()).toHaveLength(1);
    expect(dialog.getAttribute('aria-hidden')).not.toBe('true');
  });

  it('the window taking focus again after the ack restores the panel', async () => {
    const { dialog } = await mount();
    send(CLOSING, { nonce: 18, reason: 'focusLoss', maxMs: 140 });
    await flush();
    expect(dialog.hasAttribute('inert')).toBe(true);
    window.dispatchEvent(new Event('focus'));
    expect(dialog.hasAttribute('inert')).toBe(false);
  });

  it('never leaves the panel inert after unmount mid-exit', async () => {
    installAnimate(false);
    const { view, dialog } = await mount();
    send(CLOSING, { nonce: 19, reason: 'escape', maxMs: 140 });
    view.unmount();
    expect(dialog.hasAttribute('inert')).toBe(false);
  });

  it('unmounting during an exit stops the animation and unsubscribes', async () => {
    installAnimate(false);
    const unlisten = vi.fn();
    tauriMocks().listen.mockImplementation(async (name: string, handler: Handler) => { handlers.set(name, handler); return unlisten; });
    const { view } = await mount();
    send(CLOSING, { nonce: 14, reason: 'escape', maxMs: 140 });
    view.unmount();
    await flush();
    expect(animations[0].cancel).toHaveBeenCalled();
    expect(unlisten.mock.calls.length).toBeGreaterThanOrEqual(2);
  });
});
