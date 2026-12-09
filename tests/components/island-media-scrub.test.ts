import { cleanup, fireEvent, render, screen, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import IslandMediaTab from '../../src/components/island/IslandMediaTab.svelte';

// Island Media tab redesign "A2 Scrub Preview" (mockup docs/mockups/island-media-scrubber-volume-r2-mockups.html, variant A2).
// Presentation contract of src/components/island/IslandMediaTab.svelte. New session fields (cast: bindings may lag):
//   positionMs / durationMs / positionUpdatedAtMs (epoch ms) / canSeek / volume {percent, muted} | null.
// New props: onseek(positionMs), onvolume(percent), onmute(muted).
// Hooks the implementation must expose (the contract these tests pin):
//   * wave: data-testid="island-waveform", aria-hidden, one <i> per history entry (48 in production), each <i data-tint="played|preview|back|">
//     ("" = unplayed). Bar i sits at x=(i+0.5)/n. Played: x < playhead. Hover/drag target h: h>playhead -> bars with playhead<=x<h are
//     "preview"; h<playhead -> bars with h<=x<playhead are "back" (the rest of the played bars stay "played").
//   * seek: role=slider name "Seek" (aria-valuemin 0/max 100/now %/valuetext "m:ss of m:ss"); tooltip data-testid="island-seek-tip"
//     with data-visible="true|false" and the label as text; pointer events on the slider element (pointerdown/move/up/leave).
//   * times: data-testid="island-elapsed" (text m:ss), right label is a <button> named "Duration m:ss, show remaining" /
//     "Remaining m:ss, show duration" with text "m:ss" / "-m:ss"; LIVE badge text "LIVE" when durationMs is null.
//   * volume: mute <button> "Mute"/"Unmute" (aria-pressed), slider role=slider name "Volume", tooltip data-testid="island-volume-tip"
//     (data-visible), NO other percent text in the row.
const SESSION = {
  appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing',
  canPlayPause: true, canNext: true, canPrevious: true,
  positionMs: 83_000, durationMs: 225_000, positionUpdatedAtMs: 0, canSeek: true, volume: { percent: 67, muted: false }, isLive: false
};
const NOW = 1_700_000_000_000;
const make = (over: Record<string, unknown> = {}) => ({ ...SESSION, positionUpdatedAtMs: NOW, ...over });
const HISTORY = Array.from({ length: 48 }, (_, index) => ((index * 7) % 10) / 10);

let onseek: ReturnType<typeof vi.fn>;
let onvolume: ReturnType<typeof vi.fn>;
let onmute: ReturnType<typeof vi.fn>;

function mount(session: Record<string, unknown> | null = make(), over: Record<string, unknown> = {}) {
  return render(IslandMediaTab as never, {
    props: {
      session, loading: false, failed: false, title: 'Song', subtitle: 'Artist · Album', initial: 'S', artSrc: null, appIconSrc: null,
      toggleLabel: 'Pause', playing: (session as { status?: string } | null)?.status === 'playing', history: HISTORY, waveform: 'live',
      accent: undefined, rings: [], onsend: vi.fn(), onseek, onvolume, onmute, ...over
    } as never
  });
}

const W = 200; // every slider is 200px wide, left edge 0
const seekEl = () => screen.getByRole('slider', { name: 'Seek' });
const volEl = () => screen.getByRole('slider', { name: 'Volume' });
const seekTip = () => screen.getByTestId('island-seek-tip');
const volTip = () => screen.getByTestId('island-volume-tip');
const elapsed = () => screen.getByTestId('island-elapsed');
const strip = () => screen.getByTestId('island-waveform');
const bars = () => Array.from(strip().querySelectorAll('i')) as HTMLElement[];
const tints = () => bars().map((bar) => bar.getAttribute('data-tint'));
const rangeOf = (start: number, end: number) => Array.from({ length: end - start }, (_, index) => start + index);
const tipVisible = (tip: HTMLElement) => tip.getAttribute('data-visible') === 'true';
const hidden = (node: Element | null) => node === null || node.hasAttribute('hidden') || getComputedStyle(node).display === 'none' || node.closest('[hidden]') !== null;

function ptr(target: Element, type: string, x: number, extra: Record<string, unknown> = {}) {
  const init = { bubbles: true, cancelable: true, clientX: x, clientY: 5, button: 0, pointerId: 1, pointerType: 'mouse', isPrimary: true, ...extra };
  target.dispatchEvent(new (window as unknown as { PointerEvent: typeof MouseEvent }).PointerEvent(type, init));
}
const key = (target: Element, name: string) => fireEvent.keyDown(target, { key: name });

beforeEach(() => {
  onseek = vi.fn(); onvolume = vi.fn(); onmute = vi.fn();
  vi.useFakeTimers({ now: NOW });
  if (!('PointerEvent' in window)) {
    (window as unknown as Record<string, unknown>).PointerEvent = class extends MouseEvent {
      pointerId: number; pointerType: string; isPrimary: boolean;
      constructor(type: string, init: Record<string, unknown> = {}) {
        super(type, init as MouseEventInit);
        this.pointerId = Number(init.pointerId ?? 1); this.pointerType = String(init.pointerType ?? 'mouse'); this.isPrimary = Boolean(init.isPrimary ?? true);
      }
    };
  }
  for (const method of ['setPointerCapture', 'releasePointerCapture']) (Element.prototype as unknown as Record<string, unknown>)[method] = () => {};
  (Element.prototype as unknown as Record<string, unknown>).hasPointerCapture = () => true;
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
    const inSlider = this.closest('[role="slider"]') !== null;
    const width = inSlider ? W : 0;
    return { x: 0, y: 0, left: 0, top: 0, right: width, bottom: inSlider ? 12 : 0, width, height: inSlider ? 12 : 0, toJSON: () => ({}) } as DOMRect;
  });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); });

describe('ambient wave', () => {
  it('draws one bar per history entry (48), aria-hidden, each with a data-tint attribute', () => {
    mount();
    expect(strip().getAttribute('aria-hidden')).toBe('true');
    expect(bars()).toHaveLength(48);
    for (const bar of bars()) expect(bar.hasAttribute('data-tint')).toBe(true);
  });

  it('tints bars left of the playhead (83s of 225s = 36.9%) as played and the rest as unplayed', () => {
    mount();
    const playedCount = bars().filter((_, index) => (index + 0.5) / 48 < 83 / 225).length;
    expect(tints()).toEqual(bars().map((_, index) => (index < playedCount ? 'played' : '')));
  });

  it('hover forward of the playhead marks the bars between playhead and pointer as preview', () => {
    mount(make({ positionMs: 112_500 })); // playhead 0.5 -> bars 0..23 played
    ptr(seekEl(), 'pointermove', 150); // 0.75
    const expected = bars().map((_, index) => (index < 24 ? 'played' : index < 36 ? 'preview' : ''));
    expect(tints()).toEqual(expected);
    expect(tipVisible(seekTip())).toBe(true);
    expect(seekTip().textContent?.trim()).toBe('2:48');
  });

  it('hover behind the playhead marks the bars between pointer and playhead as back, earlier bars stay played', () => {
    mount(make({ positionMs: 112_500 }));
    ptr(seekEl(), 'pointermove', 50); // 0.25 -> bars 12..23 back
    expect(tints()).toEqual(bars().map((_, index) => (index < 12 ? 'played' : index < 24 ? 'back' : '')));
    expect(seekTip().textContent?.trim()).toBe('0:56');
  });

  it('leaving the slider clears the preview and hides the tooltip', () => {
    mount(make({ positionMs: 112_500 }));
    ptr(seekEl(), 'pointermove', 150);
    ptr(seekEl(), 'pointerout', 150, { relatedTarget: document.body });
    ptr(seekEl(), 'pointerleave', 150, { relatedTarget: document.body });
    expect(tints().includes('preview')).toBe(false);
    expect(tipVisible(seekTip())).toBe(false);
  });

  it('dragging paints the preview from the drag target, not just the hover', () => {
    mount(make({ positionMs: 112_500 }));
    ptr(seekEl(), 'pointerdown', 150);
    expect(tints().filter((tint) => tint === 'preview')).toHaveLength(12);
    ptr(seekEl(), 'pointermove', 50);
    expect(tints().filter((tint) => tint === 'back')).toHaveLength(12);
    expect(tints().includes('preview')).toBe(false);
    ptr(seekEl(), 'pointerup', 50);
  });

  it('live stream: every bar reads as played and nothing previews', () => {
    mount(make({ durationMs: null, positionMs: null, canSeek: false, isLive: true }));
    expect(tints().every((tint) => tint === 'played')).toBe(true);
    expect(bars()).toHaveLength(48);
  });
});

describe('seek slider semantics and pointer', () => {
  it('exposes value, bounds and a "m:ss of m:ss" value text', () => {
    mount();
    const slider = seekEl();
    expect(slider.getAttribute('aria-valuemin')).toBe('0');
    expect(slider.getAttribute('aria-valuemax')).toBe('100');
    expect(slider.getAttribute('aria-valuenow')).toBe('37'); // 83/225 = 36.9
    expect(slider.getAttribute('aria-valuetext')).toBe('1:23 of 3:45');
    expect(slider.getAttribute('aria-disabled')).not.toBe('true');
    expect(slider.tabIndex).toBe(0);
  });

  it('drag previews (elapsed label, tooltip, value) without committing, then ONE onseek on release', () => {
    mount();
    ptr(seekEl(), 'pointerdown', 100);
    expect(onseek).not.toHaveBeenCalled();
    expect(elapsed().textContent?.trim()).toBe('1:52');
    expect(tipVisible(seekTip())).toBe(true);
    expect(seekTip().textContent?.trim()).toBe('1:52');
    ptr(seekEl(), 'pointermove', 150);
    expect(elapsed().textContent?.trim()).toBe('2:48');
    expect(seekTip().textContent?.trim()).toBe('2:48');
    expect(seekEl().getAttribute('aria-valuenow')).toBe('75');
    expect(onseek).not.toHaveBeenCalled();
    ptr(seekEl(), 'pointerup', 150);
    expect(onseek).toHaveBeenCalledTimes(1);
    expect(onseek.mock.calls[0][0]).toBeCloseTo(168_750, -3);
    expect(tipVisible(seekTip())).toBe(false);
  });

  it('the preview survives the live extrapolation tick while dragging', () => {
    mount();
    ptr(seekEl(), 'pointerdown', 100);
    vi.advanceTimersByTime(3000);
    expect(elapsed().textContent?.trim()).toBe('1:52');
    ptr(seekEl(), 'pointerup', 100);
  });

  it('clamps a drag past either end to 0 and the duration', () => {
    mount();
    ptr(seekEl(), 'pointerdown', 100);
    ptr(seekEl(), 'pointermove', -50);
    ptr(seekEl(), 'pointerup', -50);
    ptr(seekEl(), 'pointerdown', 100);
    ptr(seekEl(), 'pointermove', 900);
    ptr(seekEl(), 'pointerup', 900);
    expect(onseek).toHaveBeenCalledTimes(2);
    expect(onseek.mock.calls[0][0]).toBe(0);
    expect(onseek.mock.calls[1][0]).toBeLessThanOrEqual(225_000);
    expect(onseek.mock.calls[1][0]).toBeGreaterThanOrEqual(224_000);
  });

  it('a pointercancel ends the drag with a single commit and no stuck preview', () => {
    mount();
    ptr(seekEl(), 'pointerdown', 100);
    ptr(seekEl(), 'pointercancel', 100);
    expect(onseek.mock.calls.length).toBeLessThanOrEqual(1);
    expect(tints().includes('preview')).toBe(false);
    expect(tipVisible(seekTip())).toBe(false);
  });

  it('secondary mouse buttons do not start a seek', () => {
    mount();
    ptr(seekEl(), 'pointerdown', 100, { button: 2 });
    ptr(seekEl(), 'pointerup', 100, { button: 2 });
    expect(onseek).not.toHaveBeenCalled();
  });
});

describe('seek slider keyboard', () => {
  it.each([
    ['ArrowRight', 88_000], ['ArrowUp', 88_000], ['ArrowLeft', 78_000], ['ArrowDown', 78_000],
    ['PageUp', 113_000], ['PageDown', 53_000], ['Home', 0]
  ])('%s commits one seek to %i ms', (name, expected) => {
    mount(make({ status: 'paused' }));
    key(seekEl(), name);
    expect(onseek).toHaveBeenCalledTimes(1);
    expect(onseek.mock.calls[0][0]).toBeCloseTo(expected, -3);
  });

  it('End seeks to just before the end', () => {
    mount(make({ status: 'paused' }));
    key(seekEl(), 'End');
    expect(onseek).toHaveBeenCalledTimes(1);
    expect(onseek.mock.calls[0][0]).toBeGreaterThanOrEqual(223_500);
    expect(onseek.mock.calls[0][0]).toBeLessThan(225_000);
  });

  it('clamps at the start and ignores unrelated keys', () => {
    mount(make({ status: 'paused', positionMs: 2000 }));
    key(seekEl(), 'ArrowLeft');
    expect(onseek.mock.calls[0][0]).toBe(0);
    key(seekEl(), 'a'); key(seekEl(), 'Tab');
    expect(onseek).toHaveBeenCalledTimes(1);
  });

  it('shows the target time in the tooltip after a key press and hides it after ~900 ms', () => {
    mount(make({ status: 'paused' }));
    key(seekEl(), 'ArrowRight');
    expect(tipVisible(seekTip())).toBe(true);
    vi.advanceTimersByTime(500);
    expect(tipVisible(seekTip())).toBe(true);
    vi.advanceTimersByTime(600);
    expect(tipVisible(seekTip())).toBe(false);
  });
});

describe('times below the bar', () => {
  it('elapsed is extrapolated while playing from positionMs + (now - positionUpdatedAtMs)', () => {
    mount();
    expect(elapsed().textContent?.trim()).toBe('1:23');
    vi.advanceTimersByTime(10_000);
    expect(elapsed().textContent?.trim()).toBe('1:33');
    expect(seekEl().getAttribute('aria-valuetext')).toBe('1:33 of 3:45');
  });

  it('starts from the age of the sample: a frame stamped 5 s ago shows 5 s more', () => {
    mount(make({ positionUpdatedAtMs: NOW - 5000 }));
    expect(elapsed().textContent?.trim()).toBe('1:28');
  });

  it('is frozen while paused', () => {
    mount(make({ status: 'paused' }));
    vi.advanceTimersByTime(10_000);
    expect(elapsed().textContent?.trim()).toBe('1:23');
  });

  it('never runs past the duration', () => {
    mount(make({ positionMs: 224_000 }));
    vi.advanceTimersByTime(30_000);
    expect(elapsed().textContent?.trim()).toBe('3:45');
  });

  it('the right label toggles Duration and Remaining, with matching aria-labels', () => {
    mount();
    const toggle = screen.getByRole('button', { name: 'Duration 3:45, show remaining' });
    expect(toggle.textContent?.trim()).toBe('3:45');
    fireEvent.click(toggle);
    const back = screen.getByRole('button', { name: 'Remaining 2:22, show duration' });
    expect(back.textContent?.trim()).toBe('-2:22');
    vi.advanceTimersByTime(10_000);
    expect(screen.getByRole('button', { name: 'Remaining 2:12, show duration' }).textContent?.trim()).toBe('-2:12');
    fireEvent.click(screen.getByRole('button', { name: /^Remaining/ }));
    expect(screen.getByRole('button', { name: /^Duration 3:45/ }).textContent?.trim()).toBe('3:45');
  });

  it('formats hour-long tracks as h:mm:ss', () => {
    mount(make({ durationMs: 3_725_000, positionMs: 61_000 }));
    expect(screen.getByRole('button', { name: /^Duration 1:02:05/ }).textContent?.trim()).toBe('1:02:05');
  });
});

describe('live stream and unseekable sources', () => {
  it('live (isLive, durationMs null): LIVE badge, no times, seek disabled and not focusable', () => {
    mount(make({ durationMs: null, positionMs: null, canSeek: false, isLive: true }));
    expect(screen.getByText('LIVE')).toBeTruthy();
    expect(hidden(screen.queryByTestId('island-elapsed'))).toBe(true);
    expect(screen.queryByRole('button', { name: /^(Duration|Remaining)/ })).toBeNull();
    const slider = seekEl();
    expect(slider.getAttribute('aria-disabled')).toBe('true');
    expect(slider.tabIndex).toBe(-1);
    key(slider, 'ArrowRight'); ptr(slider, 'pointerdown', 100); ptr(slider, 'pointerup', 100);
    expect(onseek).not.toHaveBeenCalled();
  });

  it('a seekable track shows no LIVE badge', () => {
    mount();
    expect(hidden(screen.queryByText('LIVE'))).toBe(true);
  });

  it('canSeek=false with a known duration: disabled, tip names the app on hover and press, no onseek', () => {
    mount(make({ canSeek: false }));
    const slider = seekEl();
    expect(slider.getAttribute('aria-disabled')).toBe('true');
    expect(slider.tabIndex).toBe(-1);
    expect(slider.getAttribute('aria-valuetext')).toContain('seeking not supported');
    ptr(slider, 'pointermove', 100);
    expect(tipVisible(seekTip())).toBe(true);
    expect(seekTip().textContent?.trim()).toBe('Spotify does not support seeking');
    ptr(slider, 'pointerout', 100, { relatedTarget: document.body });
    ptr(slider, 'pointerleave', 100, { relatedTarget: document.body });
    ptr(slider, 'pointerdown', 100);
    expect(seekTip().textContent?.trim()).toBe('Spotify does not support seeking');
    ptr(slider, 'pointerup', 100);
    key(slider, 'ArrowRight');
    expect(onseek).not.toHaveBeenCalled();
    expect(elapsed().textContent?.trim()).toBe('1:23');
  });

  it('a hover on an unseekable bar never paints a preview', () => {
    mount(make({ canSeek: false }));
    ptr(seekEl(), 'pointermove', 190);
    expect(tints().some((tint) => tint === 'preview' || tint === 'back')).toBe(false);
  });
});

describe('volume row', () => {
  const row = () => screen.getByRole('button', { name: /^(Mute|Unmute)$/ }).parentElement as HTMLElement;
  const percentTexts = () => {
    const found: string[] = [];
    const walk = (node: Element) => {
      if (node.getAttribute('data-testid') === 'island-volume-tip') return;
      const own = Array.from(node.childNodes).filter((child) => child.nodeType === 3).map((child) => child.textContent ?? '').join('').trim();
      if (/\d\s*%/.test(own)) found.push(own);
      Array.from(node.children).forEach(walk);
    };
    walk(row());
    return found;
  };

  it('mute button + Volume slider with value text; muted flips name, pressed and value text', () => {
    const { unmount } = mount();
    const mute = screen.getByRole('button', { name: 'Mute' });
    expect(mute.getAttribute('aria-pressed')).toBe('false');
    expect(volEl().getAttribute('aria-valuenow')).toBe('67');
    expect(volEl().getAttribute('aria-valuetext')).toBe('67%');
    expect(volEl().getAttribute('aria-valuemin')).toBe('0');
    expect(volEl().getAttribute('aria-valuemax')).toBe('100');
    unmount();
    mount(make({ volume: { percent: 67, muted: true } }));
    expect(screen.getByRole('button', { name: 'Unmute' }).getAttribute('aria-pressed')).toBe('true');
    expect(volEl().getAttribute('aria-valuetext')).toBe('Muted (67%)');
    expect(volEl().getAttribute('aria-valuenow')).toBe('0');
  });

  it('REGRESSION: the row shows NO percent label to the right of the slider (resting, hovering, dragging, after keys)', () => {
    mount();
    expect(percentTexts()).toEqual([]);
    expect(row().querySelector('.pct, [data-el="volpct"]')).toBeNull();
    ptr(volEl(), 'pointerdown', 100);
    expect(percentTexts()).toEqual([]);
    ptr(volEl(), 'pointerup', 100);
    key(volEl(), 'ArrowRight');
    expect(percentTexts()).toEqual([]);
    // the percent exists only as the tooltip
    expect(volTip().textContent).toMatch(/\d+%/);
    expect(volTip().getAttribute('aria-hidden')).toBe('true');
  });

  it('the tooltip is hidden at rest', () => {
    mount();
    expect(tipVisible(volTip())).toBe(false);
  });

  it('dragging calls onvolume live and shows NN% in the tooltip until release', () => {
    mount();
    ptr(volEl(), 'pointerdown', 40);
    expect(onvolume).toHaveBeenLastCalledWith(20);
    expect(tipVisible(volTip())).toBe(true);
    expect(volTip().textContent?.trim()).toBe('20%');
    ptr(volEl(), 'pointermove', 100);
    expect(onvolume).toHaveBeenLastCalledWith(50);
    expect(volTip().textContent?.trim()).toBe('50%');
    expect(volEl().getAttribute('aria-valuenow')).toBe('50');
    ptr(volEl(), 'pointerup', 100);
    expect(tipVisible(volTip())).toBe(false);
    expect(onvolume.mock.calls.length).toBeGreaterThanOrEqual(2);
    for (const [percent] of onvolume.mock.calls) expect(Number.isInteger(percent) && percent >= 0 && percent <= 100).toBe(true);
  });

  it.each([
    ['ArrowRight', 72], ['ArrowUp', 72], ['ArrowLeft', 62], ['ArrowDown', 62], ['PageUp', 77], ['PageDown', 57], ['Home', 0], ['End', 100]
  ])('%s -> onvolume(%i) and flashes the tooltip for ~900 ms', (name, expected) => {
    mount();
    key(volEl(), name);
    expect(onvolume).toHaveBeenCalledTimes(1);
    expect(onvolume).toHaveBeenCalledWith(expected);
    expect(tipVisible(volTip())).toBe(true);
    expect(volTip().textContent?.trim()).toBe(`${expected}%`);
    vi.advanceTimersByTime(1000);
    expect(tipVisible(volTip())).toBe(false);
  });

  it('the wheel steps 5% (up raises, down lowers), flashes the tooltip and clamps at 0 and 100', () => {
    const { unmount } = mount();
    fireEvent.wheel(volEl(), { deltaY: -100 });
    expect(onvolume).toHaveBeenLastCalledWith(72);
    expect(tipVisible(volTip())).toBe(true);
    unmount();
    mount(make({ volume: { percent: 67, muted: false } }));
    fireEvent.wheel(volEl(), { deltaY: 100 });
    expect(onvolume).toHaveBeenLastCalledWith(62);
    cleanup();
    mount(make({ volume: { percent: 98, muted: false } }));
    fireEvent.wheel(volEl(), { deltaY: -100 });
    expect(onvolume).toHaveBeenLastCalledWith(100);
    cleanup();
    mount(make({ volume: { percent: 2, muted: false } }));
    fireEvent.wheel(volEl(), { deltaY: 100 });
    expect(onvolume).toHaveBeenLastCalledWith(0);
  });

  it('the wheel does not scroll the page (default prevented)', () => {
    mount();
    const event = new WheelEvent('wheel', { deltaY: -100, bubbles: true, cancelable: true });
    volEl().dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
  });

  it('the mute button calls onmute(!muted) both ways', () => {
    const { unmount } = mount();
    fireEvent.click(screen.getByRole('button', { name: 'Mute' }));
    expect(onmute).toHaveBeenCalledWith(true);
    unmount();
    mount(make({ volume: { percent: 67, muted: true } }));
    fireEvent.click(screen.getByRole('button', { name: 'Unmute' }));
    expect(onmute).toHaveBeenLastCalledWith(false);
    expect(onmute).toHaveBeenCalledTimes(2);
  });

  // Assumption (mockup has no state for it): without a volume (volume null) the row is absent or the slider is aria-disabled.
  it('volume null: the row is absent or disabled, and nothing is sent', () => {
    mount(make({ volume: null }));
    const slider = screen.queryByRole('slider', { name: 'Volume' });
    if (slider) {
      expect(slider.getAttribute('aria-disabled')).toBe('true');
      key(slider, 'ArrowRight');
      fireEvent.wheel(slider, { deltaY: -100 });
    }
    expect(onvolume).not.toHaveBeenCalled();
    const mute = screen.queryByRole('button', { name: /^(Mute|Unmute)$/ });
    if (mute) expect((mute as HTMLButtonElement).disabled || mute.getAttribute('aria-disabled') === 'true').toBe(true);
  });
});

describe('regression: existing Media tab stays intact', () => {
  it('keeps the transport and the empty state', () => {
    mount();
    const panel = within(document.body);
    expect(panel.getByRole('button', { name: 'Previous track' })).toBeTruthy();
    expect(panel.getByRole('button', { name: 'Pause' })).toBeTruthy();
    expect(panel.getByRole('button', { name: 'Next track' })).toBeTruthy();
    cleanup();
    mount(null);
    expect(screen.getByText('Nothing playing')).toBeTruthy();
    expect(screen.queryByRole('slider')).toBeNull();
  });
});
