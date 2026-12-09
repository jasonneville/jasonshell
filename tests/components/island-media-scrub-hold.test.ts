import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import IslandMediaTab from '../../src/components/island/IslandMediaTab.svelte';

// IslandMediaTab: optimistic holds, source-capability changes mid-gesture, aborted drags and the "no timeline, not live" state.
//  * live = isLive true (parser: only with durationMs null). durationMs null && !isLive: plain disabled seek, no times, no LIVE
//    badge, valuetext "Seeking unavailable", hover tip "<app> does not support seeking", every bar `played`.
//  * a committed seek is held until the feed confirms it (within 1 s of the held position) or 1.5 s pass (OPTIMISTIC_HOLD_MS).
//  * a volume drag ignores feed frames throughout; after release / key / wheel the set value wins for 800 ms (VOLUME_HOLD_MS).
//  * canSeek -> false (or durationMs -> null) mid-drag releases the drag (onscrubchange(false)) and sends no seek on pointerup;
//    lostpointercapture and window blur abort a drag like pointercancel, for seek and volume alike.
const NOW = 1_700_000_000_000;
const SESSION = {
  appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'paused',
  canPlayPause: true, canNext: true, canPrevious: true,
  positionMs: 83_000, durationMs: 225_000, positionUpdatedAtMs: NOW, canSeek: true, isLive: false, volume: { percent: 67, muted: false }
};
const make = (over: Record<string, unknown> = {}) => ({ ...SESSION, ...over });
const HISTORY = Array.from({ length: 48 }, (_, index) => ((index * 7) % 10) / 10);
type PointerCtor = new (type: string, init: Record<string, unknown>) => Event;

let onseek: ReturnType<typeof vi.fn>;
let onvolume: ReturnType<typeof vi.fn>;
let onscrubchange: ReturnType<typeof vi.fn>;
let view: ReturnType<typeof render>;

function mount(session: Record<string, unknown> = make()) {
  view = render(IslandMediaTab as never, {
    props: {
      session, loading: false, failed: false, title: 'Song', subtitle: 'Artist · Album', initial: 'S', artSrc: null, appIconSrc: null,
      toggleLabel: 'Play', playing: session.status === 'playing', history: HISTORY, waveform: 'live', accent: undefined, rings: [],
      onsend: vi.fn(), onseek, onvolume, onmute: vi.fn(), onscrubchange
    } as never
  });
}
const feed = (over: Record<string, unknown>) => view.rerender({ session: make(over), playing: over.status === 'playing' } as never);

const seekEl = () => screen.getByRole('slider', { name: 'Seek' });
const volEl = () => screen.getByRole('slider', { name: 'Volume' });
const seekTip = () => screen.getByTestId('island-seek-tip');
const volTip = () => screen.getByTestId('island-volume-tip');
const elapsed = () => screen.getByTestId('island-elapsed').textContent?.trim();
const tints = () => (Array.from(screen.getByTestId('island-waveform').querySelectorAll('i')) as HTMLElement[]).map((bar) => bar.getAttribute('data-tint'));
const visible = (tip: HTMLElement) => tip.getAttribute('data-visible') === 'true';
const ptr = (target: Element, type: string, x = 0) => target.dispatchEvent(new (window as unknown as { PointerEvent: PointerCtor }).PointerEvent(type, {
  bubbles: true, cancelable: true, clientX: x, clientY: 5, button: 0, pointerId: 1, pointerType: 'mouse', isPrimary: true
}));
const key = (target: Element, name: string) => fireEvent.keyDown(target, { key: name });

beforeEach(() => {
  onseek = vi.fn(); onvolume = vi.fn(); onscrubchange = vi.fn();
  vi.useFakeTimers({ now: NOW });
  if (!('PointerEvent' in window)) {
    (window as unknown as Record<string, unknown>).PointerEvent = class extends MouseEvent {
      pointerId: number; pointerType: string; isPrimary: boolean;
      constructor(type: string, init: Record<string, unknown> = {}) {
        super(type, init as MouseEventInit);
        this.pointerId = Number(init.pointerId ?? 1); this.pointerType = String(init.pointerType ?? 'mouse'); this.isPrimary = true;
      }
    };
  }
  for (const method of ['setPointerCapture', 'releasePointerCapture']) (Element.prototype as unknown as Record<string, unknown>)[method] = () => {};
  (Element.prototype as unknown as Record<string, unknown>).hasPointerCapture = () => true;
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
    const width = this.closest('[role="slider"]') ? 200 : 0;
    return { x: 0, y: 0, left: 0, top: 0, right: width, bottom: width ? 12 : 0, width, height: width ? 12 : 0, toJSON: () => ({}) } as DOMRect;
  });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); });

describe('no timeline but not live', () => {
  const noTimeline = { durationMs: null, positionMs: null, positionUpdatedAtMs: null, canSeek: false, isLive: false };

  it('is a plain disabled seek: no LIVE badge, no times, "Seeking unavailable", every bar played', () => {
    mount(make(noTimeline));
    expect(screen.queryByText('LIVE')).toBeNull();
    expect(screen.queryByText('Live')).toBeNull();
    expect(screen.queryByTestId('island-elapsed')).toBeNull();
    expect(screen.queryByRole('button', { name: /^(Duration|Remaining)/ })).toBeNull();
    expect(seekEl().getAttribute('aria-disabled')).toBe('true');
    expect(seekEl().tabIndex).toBe(-1);
    expect(seekEl().getAttribute('aria-valuetext')).toBe('Seeking unavailable');
    expect(tints().every((tint) => tint === 'played')).toBe(true);
  });

  it('hover and press explain that the app does not support seeking; nothing seeks', () => {
    mount(make(noTimeline));
    ptr(seekEl(), 'pointermove', 100);
    expect(visible(seekTip())).toBe(true);
    expect(seekTip().textContent?.trim()).toBe('Spotify does not support seeking');
    ptr(seekEl(), 'pointerout', 100);
    ptr(seekEl(), 'pointerdown', 100);
    expect(seekTip().textContent?.trim()).toBe('Spotify does not support seeking');
    ptr(seekEl(), 'pointerup', 100);
    key(seekEl(), 'ArrowRight');
    expect(onseek).not.toHaveBeenCalled();
    expect(onscrubchange).not.toHaveBeenCalledWith(true);
  });

  it('isLive true on the same frame shows the LIVE badge and no explanation tip', () => {
    mount(make({ ...noTimeline, isLive: true }));
    expect(screen.getByText('LIVE')).toBeTruthy();
    expect(seekEl().getAttribute('aria-valuetext')).toBe('Live stream, seeking unavailable');
    ptr(seekEl(), 'pointermove', 100);
    expect(seekTip().textContent ?? '').not.toMatch(/does not support/);
  });
});

describe('optimistic seek hold', () => {
  it('a stale feed frame after a commit keeps the target', async () => {
    mount();
    key(seekEl(), 'ArrowRight'); // 83 s -> 88 s
    expect(onseek).toHaveBeenCalledTimes(1);
    expect(elapsed()).toBe('1:28');
    await feed({ positionMs: 83_000, positionUpdatedAtMs: NOW });
    expect(elapsed()).toBe('1:28');
    vi.advanceTimersByTime(900);
    await feed({ positionMs: 83_000, positionUpdatedAtMs: NOW });
    expect(elapsed()).toBe('1:28');
    expect(seekEl().getAttribute('aria-valuetext')).toBe('1:28 of 3:45');
  });

  it('a confirming frame within 1 s releases the hold early (later frames win again)', async () => {
    mount();
    key(seekEl(), 'ArrowRight');
    vi.advanceTimersByTime(300);
    await feed({ positionMs: 88_000, positionUpdatedAtMs: Date.now() });
    vi.advanceTimersByTime(300);
    expect(elapsed()).toBe('1:28');
    await feed({ positionMs: 150_000, positionUpdatedAtMs: Date.now() });
    vi.advanceTimersByTime(300);
    expect(elapsed()).toBe('2:30');
  });

  it('the hold expires at 1.5 s when the feed never confirms', async () => {
    mount();
    key(seekEl(), 'ArrowRight');
    vi.advanceTimersByTime(1300);
    await feed({ positionMs: 83_000, positionUpdatedAtMs: NOW });
    expect(elapsed()).toBe('1:28');
    vi.advanceTimersByTime(300); // 1.6 s after the commit
    expect(elapsed()).toBe('1:23');
  });

  it('while playing the held target keeps advancing', async () => {
    mount(make({ status: 'playing', positionUpdatedAtMs: NOW }));
    key(seekEl(), 'ArrowRight');
    vi.advanceTimersByTime(1000);
    await feed({ status: 'playing', positionMs: 83_000, positionUpdatedAtMs: NOW });
    expect(elapsed()).toBe('1:29');
  });
});

describe('volume hold', () => {
  it('a drag ignores feed frames, then the row falls back to the feed 800 ms after release', async () => {
    mount();
    ptr(volEl(), 'pointerdown', 40);
    expect(volEl().getAttribute('aria-valuenow')).toBe('20');
    await feed({ volume: { percent: 67, muted: false } });
    vi.advanceTimersByTime(3000);
    await feed({ volume: { percent: 10, muted: false } });
    expect(volEl().getAttribute('aria-valuenow')).toBe('20');
    ptr(volEl(), 'pointermove', 100);
    await feed({ volume: { percent: 5, muted: false } });
    expect(volEl().getAttribute('aria-valuenow')).toBe('50');
    ptr(volEl(), 'pointerup', 100);
    vi.advanceTimersByTime(700);
    await feed({ volume: { percent: 10, muted: false } });
    expect(volEl().getAttribute('aria-valuenow')).toBe('50');
    vi.advanceTimersByTime(200);
    expect(volEl().getAttribute('aria-valuenow')).toBe('10');
  });

  it('a key step holds for 800 ms, then the feed wins', async () => {
    mount();
    key(volEl(), 'ArrowRight');
    expect(volEl().getAttribute('aria-valuenow')).toBe('72');
    vi.advanceTimersByTime(500);
    await feed({ volume: { percent: 67, muted: false } });
    expect(volEl().getAttribute('aria-valuenow')).toBe('72');
    vi.advanceTimersByTime(400);
    expect(volEl().getAttribute('aria-valuenow')).toBe('67');
  });
});

describe('seekability lost mid-drag', () => {
  it('canSeek -> false releases the drag, the wave tint, the tip and the surface hold; pointerup sends no seek', async () => {
    mount();
    ptr(seekEl(), 'pointerdown', 150);
    expect(onscrubchange).toHaveBeenLastCalledWith(true);
    expect(tints().includes('preview')).toBe(true);
    await feed({ canSeek: false });
    expect(onscrubchange).toHaveBeenLastCalledWith(false);
    expect(tints().some((tint) => tint === 'preview' || tint === 'back')).toBe(false);
    expect(visible(seekTip())).toBe(false);
    expect(elapsed()).toBe('1:23');
    ptr(seekEl(), 'pointerup', 150);
    expect(onseek).not.toHaveBeenCalled();
    expect(seekEl().getAttribute('aria-disabled')).toBe('true');
  });

  it('durationMs -> null mid-drag releases the drag and sends no seek', async () => {
    mount();
    ptr(seekEl(), 'pointerdown', 150);
    await feed({ durationMs: null, positionMs: null, positionUpdatedAtMs: null, canSeek: false });
    expect(onscrubchange).toHaveBeenLastCalledWith(false);
    ptr(seekEl(), 'pointerup', 150);
    expect(onseek).not.toHaveBeenCalled();
    expect(seekEl().getAttribute('aria-valuetext')).toBe('Seeking unavailable');
  });

  it('a held seek is dropped when seeking is lost', async () => {
    mount();
    key(seekEl(), 'ArrowRight');
    await feed({ canSeek: false, positionMs: 83_000 });
    await feed({ canSeek: true, positionMs: 83_000 });
    expect(elapsed()).toBe('1:23');
  });

  it('a pointerup after a normal drag still releases the surface hold exactly once', () => {
    mount();
    ptr(seekEl(), 'pointerdown', 100);
    ptr(seekEl(), 'pointerup', 100);
    expect(onscrubchange.mock.calls).toEqual([[true], [false]]);
    expect(onseek).toHaveBeenCalledTimes(1);
  });
});

describe('aborted drags', () => {
  it.each([
    ['lostpointercapture', () => ptr(seekEl(), 'lostpointercapture', 100)],
    ['window blur', () => window.dispatchEvent(new Event('blur'))],
    ['pointercancel', () => ptr(seekEl(), 'pointercancel', 100)]
  ])('seek: %s ends the drag (no stuck preview or surface hold) and never seeks twice', (_name, abort) => {
    mount();
    ptr(seekEl(), 'pointerdown', 100);
    ptr(seekEl(), 'pointermove', 150);
    abort();
    expect(onscrubchange).toHaveBeenLastCalledWith(false);
    expect(tints().includes('preview')).toBe(false);
    expect(visible(seekTip())).toBe(false);
    const sent = onseek.mock.calls.length;
    expect(sent).toBeLessThanOrEqual(1);
    ptr(seekEl(), 'pointermove', 190);
    ptr(seekEl(), 'pointerup', 190);
    expect(onseek.mock.calls.length).toBe(sent);
    expect(onscrubchange.mock.calls.filter(([active]) => active === false)).toHaveLength(1);
  });

  it.each([
    ['lostpointercapture', () => ptr(volEl(), 'lostpointercapture', 100)],
    ['window blur', () => window.dispatchEvent(new Event('blur'))],
    ['pointercancel', () => ptr(volEl(), 'pointercancel', 100)]
  ])('volume: %s ends the drag, hides the tip and releases the hold', async (_name, abort) => {
    mount();
    ptr(volEl(), 'pointerdown', 40);
    ptr(volEl(), 'pointermove', 100);
    expect(visible(volTip())).toBe(true);
    abort();
    expect(visible(volTip())).toBe(false);
    const sent = onvolume.mock.calls.length;
    ptr(volEl(), 'pointermove', 190);
    expect(onvolume.mock.calls.length).toBe(sent);
    await feed({ volume: { percent: 10, muted: false } });
    vi.advanceTimersByTime(900);
    expect(volEl().getAttribute('aria-valuenow')).toBe('10');
  });

  it('a blur with no drag in progress does nothing', () => {
    mount();
    window.dispatchEvent(new Event('blur'));
    expect(onscrubchange).not.toHaveBeenCalled();
    expect(onseek).not.toHaveBeenCalled();
    expect(onvolume).not.toHaveBeenCalled();
  });
});
