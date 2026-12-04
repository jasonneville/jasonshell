import { describe, expect, it } from 'vitest';
import { defaultShellSettings } from '../../src/lib/settings';
import { indicatorLabel, indicatorText, parseVirtualDesktopSnapshot } from '../../src/features/top-bar/virtualDesktops';

// PRD-24 renderer helpers. Required API in src/features/top-bar/virtualDesktops.ts:
//  * type VirtualDesktopSnapshot = { count; currentIndex: number|null; currentName: string|null; desktops: {id,index,name}[] }
//  * parseVirtualDesktopSnapshot(value: unknown): VirtualDesktopSnapshot | null   (strict: any malformed frame -> null)
//  * indicatorLabel(s: VirtualDesktopSnapshot | null): string | null  e.g. "Virtual desktop 2 of 3: Work"
//  * indicatorText(s: VirtualDesktopSnapshot | null): string | null   "2" for a default name, "2 Work" for a custom one
//  Both return null (indicator hidden) when the snapshot is null, count <= 1 or currentIndex is null.
const snap = (over: Record<string, unknown> = {}) => ({
  count: 3,
  currentIndex: 2,
  currentName: 'Work',
  desktops: [
    { id: '{A}', index: 1, name: 'Desktop 1' },
    { id: '{B}', index: 2, name: 'Work' },
    { id: '{C}', index: 3, name: 'Desktop 3' }
  ],
  ...over
});

describe('parseVirtualDesktopSnapshot', () => {
  it('accepts a well formed snapshot unchanged', () => {
    expect(parseVirtualDesktopSnapshot(snap())).toEqual(snap());
  });

  it('accepts a null current desktop (unknown) and an empty list', () => {
    expect(parseVirtualDesktopSnapshot(snap({ currentIndex: null, currentName: null }))).not.toBeNull();
    expect(parseVirtualDesktopSnapshot({ count: 0, currentIndex: null, currentName: null, desktops: [] })).not.toBeNull();
  });

  it.each([
    ['null', null],
    ['undefined', undefined],
    ['a string', 'x'],
    ['an array', []],
    ['count not a number', snap({ count: '3' })],
    ['negative count', snap({ count: -1 })],
    ['fractional count', snap({ count: 2.5 })],
    ['count disagrees with desktops', snap({ count: 4 })],
    ['currentIndex 0 (1-based)', snap({ currentIndex: 0 })],
    ['currentIndex beyond count', snap({ currentIndex: 4 })],
    ['currentIndex a string', snap({ currentIndex: '2' })],
    ['currentName not a string', snap({ currentName: 5 })],
    ['desktops missing', snap({ desktops: undefined })],
    ['desktops not an array', snap({ desktops: {} })],
    ['desktop entry with a numeric id', snap({ desktops: [{ id: 1, index: 1, name: 'x' }, { id: '{B}', index: 2, name: 'y' }, { id: '{C}', index: 3, name: 'z' }] })],
    ['desktop entry missing name', snap({ desktops: [{ id: '{A}', index: 1 }, { id: '{B}', index: 2, name: 'y' }, { id: '{C}', index: 3, name: 'z' }] })],
    ['desktop index out of sequence', snap({ desktops: [{ id: '{A}', index: 2, name: 'a' }, { id: '{B}', index: 2, name: 'b' }, { id: '{C}', index: 3, name: 'c' }] })]
  ])('rejects %s', (_label, value) => {
    expect(parseVirtualDesktopSnapshot(value)).toBeNull();
  });

  it('does not alias or mutate the input frame', () => {
    const input = snap();
    const copy = structuredClone(input);
    const parsed = parseVirtualDesktopSnapshot(input);
    expect(input).toEqual(copy);
    expect(parsed).not.toBe(input);
  });
});

describe('indicatorLabel and indicatorText', () => {
  it('label names the position, the total and the desktop name', () => {
    expect(indicatorLabel(snap() as never)).toBe('Virtual desktop 2 of 3: Work');
    expect(indicatorLabel(snap({ currentIndex: 3, currentName: 'Desktop 3' }) as never)).toBe('Virtual desktop 3 of 3: Desktop 3');
  });

  it('text is just the number for a default "Desktop N" name', () => {
    expect(indicatorText(snap({ currentIndex: 3, currentName: 'Desktop 3' }) as never)).toBe('3');
  });

  it('text appends a custom name', () => {
    expect(indicatorText(snap() as never)).toBe('2 Work');
  });

  it('a name that merely resembles the default for another number is custom', () => {
    expect(indicatorText(snap({ currentName: 'Desktop 3' }) as never)).toBe('2 Desktop 3');
  });

  it.each([
    ['null snapshot', null],
    ['a single desktop', snap({ count: 1, currentIndex: 1, currentName: 'Desktop 1', desktops: [{ id: '{A}', index: 1, name: 'Desktop 1' }] })],
    ['zero desktops', snap({ count: 0, currentIndex: null, currentName: null, desktops: [] })],
    ['unknown current desktop', snap({ currentIndex: null, currentName: null })]
  ])('hides (null) for %s', (_label, value) => {
    expect(indicatorLabel(value as never)).toBeNull();
    expect(indicatorText(value as never)).toBeNull();
  });
});

describe('taskbar.showAllDesktops setting default', () => {
  it('defaults to false in the renderer default settings', () => {
    expect((defaultShellSettings() as unknown as { taskbar: { showAllDesktops: boolean } }).taskbar).toEqual({ showAllDesktops: false });
  });
});
