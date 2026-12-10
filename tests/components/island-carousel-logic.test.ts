import { describe, expect, it } from 'vitest';
import {
  ISLAND_TABS,
  createWheelStepper,
  isEditableTarget,
  openingTab,
  slideDirection,
  stepTab,
  tabForDigit
} from '../../src/features/island/carousel';

// Pure carousel helpers for the island panel (src/features/island/carousel.ts). jsdom is here only for isEditableTarget.
//  * ISLAND_TABS = ['media', 'weather'] (order = carousel order).
//  * stepTab(tabs, current, delta): clamped, never wraps; delta may be any integer.
//  * tabForDigit(tabs, key): '1'..'9' -> the Nth tab when it exists, else null (a key is a one-character string).
//  * isEditableTarget(target): true for input / textarea / select / contenteditable (and their descendants); false for
//    buttons, plain elements, null and non-elements. (jsdom does not implement isContentEditable: the contenteditable
//    cases run in the real-browser spec tests/browser/specs/island-carousel.spec.mjs.)
//  * openingTab(lastTab, mediaStartedSinceClose): remembered tab, except Media when a session started playing since close.
//  * slideDirection(tabs, from, to): going forward the pane travels 'left', going back 'right', no travel null.
//  * createWheelStepper(throttleMs = 250)(deltaY, nowMs): +1 next, -1 previous, 0 ignored; the throttle runs from the last
//    ACCEPTED step, so a trackpad flick (many events) is one step.

describe('ISLAND_TABS', () => {
  it('is exactly Media, Weather then News', () => {
    expect([...ISLAND_TABS]).toEqual(['media', 'weather', 'news']);
  });
});

describe('stepTab', () => {
  it('moves one tab and clamps at both ends without wrapping', () => {
    expect(stepTab(ISLAND_TABS, 'media', 1)).toBe('weather');
    expect(stepTab(ISLAND_TABS, 'weather', -1)).toBe('media');
    expect(stepTab(ISLAND_TABS, 'weather', 1)).toBe('news');
    expect(stepTab(ISLAND_TABS, 'news', 1)).toBe('news');
    expect(stepTab(ISLAND_TABS, 'media', -1)).toBe('media');
  });

  it('a zero delta stays and large deltas clamp', () => {
    expect(stepTab(ISLAND_TABS, 'media', 0)).toBe('media');
    expect(stepTab(ISLAND_TABS, 'weather', 0)).toBe('weather');
    expect(stepTab(ISLAND_TABS, 'media', 99)).toBe('news');
    expect(stepTab(ISLAND_TABS, 'news', -99)).toBe('media');
  });

  it('is generic over the tab list (a longer list steps through the middle)', () => {
    const tabs = ['media', 'weather', 'extra'] as unknown as typeof ISLAND_TABS;
    expect(stepTab(tabs, 'weather', 1)).toBe('extra');
    expect(stepTab(tabs, 'extra', 1)).toBe('extra');
    expect(stepTab(tabs, 'extra', -2)).toBe('media');
  });
});

describe('tabForDigit', () => {
  it('maps 1, 2 and 3 to the three tabs', () => {
    expect(tabForDigit(ISLAND_TABS, '1')).toBe('media');
    expect(tabForDigit(ISLAND_TABS, '2')).toBe('weather');
    expect(tabForDigit(ISLAND_TABS, '3')).toBe('news');
  });

  it.each(['0', '4', '9', 'a', 'A', '', ' ', '12', '1 ', '-1', '٢', 'Enter', 'ArrowRight', '[', ']'])('%j is not a tab', (key) => {
    expect(tabForDigit(ISLAND_TABS, key)).toBeNull();
  });
});

describe('isEditableTarget', () => {
  const make = (html: string) => {
    const host = document.createElement('div');
    host.innerHTML = html;
    document.body.appendChild(host);
    return { host, el: host.firstElementChild as HTMLElement };
  };

  it.each([
    ['text input', '<input type="text">'],
    ['search input', '<input type="search">'],
    ['input without a type', '<input>'],
    ['textarea', '<textarea></textarea>'],
    ['select', '<select><option>a</option></select>']
  ])('%s is editable', (_name, html) => {
    const { host, el } = make(html);
    expect(isEditableTarget(el)).toBe(true);
    host.remove();
  });

  it.each([
    ['button', '<button>Go</button>'],
    ['div', '<div></div>'],
    ['anchor', '<a href="#">x</a>']
  ])('%s is not editable', (_name, html) => {
    const { host, el } = make(html);
    expect(isEditableTarget(el)).toBe(false);
    host.remove();
  });

  it('null, window and document are not editable', () => {
    expect(isEditableTarget(null)).toBe(false);
    expect(isEditableTarget(window)).toBe(false);
    expect(isEditableTarget(document)).toBe(false);
  });
});

describe('openingTab', () => {
  it('opens on the remembered tab', () => {
    expect(openingTab('weather', false)).toBe('weather');
    expect(openingTab('media', false)).toBe('media');
  });

  it('opens on Media when a session started playing since the panel was closed', () => {
    expect(openingTab('weather', true)).toBe('media');
    expect(openingTab('media', true)).toBe('media');
  });

  it('an unknown remembered tab opens on Media', () => {
    expect(openingTab('news', false)).toBe('news');
    expect(openingTab('news', true)).toBe('media');
    for (const junk of ['maps', '', null, undefined, 3]) expect(openingTab(junk as never, false)).toBe('media');
  });
});

describe('slideDirection', () => {
  it('forward slides left, back slides right, no travel is null', () => {
    expect(slideDirection(ISLAND_TABS, 'media', 'weather')).toBe('left');
    expect(slideDirection(ISLAND_TABS, 'weather', 'media')).toBe('right');
    expect(slideDirection(ISLAND_TABS, 'media', 'media')).toBeNull();
    expect(slideDirection(ISLAND_TABS, 'weather', 'weather')).toBeNull();
    expect(slideDirection(ISLAND_TABS, 'weather', 'news')).toBe('left');
    expect(slideDirection(ISLAND_TABS, 'news', 'media')).toBe('right');
  });
});

describe('createWheelStepper', () => {
  it('steps once per gesture: positive deltaY next, negative previous', () => {
    const step = createWheelStepper();
    expect(step(120, 1000)).toBe(1);
    const other = createWheelStepper();
    expect(other(-120, 1000)).toBe(-1);
  });

  it('ignores the rest of a flick and measures the throttle from the last accepted step', () => {
    const step = createWheelStepper(250);
    expect(step(100, 1000)).toBe(1);
    expect(step(100, 1100)).toBe(0);
    expect(step(100, 1200)).toBe(0);
    expect(step(100, 1249)).toBe(0);
    expect(step(100, 1250)).toBe(1);
    expect(step(-100, 1400)).toBe(0);
    expect(step(-100, 1500)).toBe(-1);
  });

  it('a zero or non-finite delta is ignored and does not start the throttle', () => {
    const step = createWheelStepper(250);
    expect(step(0, 1000)).toBe(0);
    expect(step(Number.NaN, 1001)).toBe(0);
    expect(step(Number.POSITIVE_INFINITY, 1002)).toBe(0);
    expect(step(10, 1003)).toBe(1);
  });

  it('honours a custom throttle and keeps separate state per stepper', () => {
    const slow = createWheelStepper(500);
    const fast = createWheelStepper(50);
    expect(slow(1, 10_000)).toBe(1);
    expect(fast(1, 10_000)).toBe(1);
    expect(slow(1, 10_400)).toBe(0);
    expect(fast(1, 10_060)).toBe(1);
    expect(slow(1, 10_500)).toBe(1);
  });
});
