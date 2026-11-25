import { describe, expect, it, vi } from 'vitest';
import { PointerReorderDrag } from '../../src/lib/pointerReorderDrag.svelte';
import { SearchController } from '../../src/features/top-bar/topBarSearch.svelte';
import { SearchActivator } from '../../src/features/top-bar/topBarSearchActivation';
import { TopBarRefs } from '../../src/features/top-bar/topBarRefs';
import { taskbarGroupDragDelta, taskbarGroupOrderFromDisplacement } from '../../src/lib/taskbarGroups';

const pointer = (x: number, id = 1) => ({ pointerId: id, clientX: x, currentTarget: document.createElement('button') } as unknown as PointerEvent);
const rects = [
  { key: 'a', left: 0, width: 40 },
  { key: 'b', left: 40, width: 40 },
  { key: 'c', left: 80, width: 40 }
];

describe('PointerReorderDrag', () => {
  const make = () => new PointerReorderDrag<string>({
    hasStarted: (start, current) => Math.abs(current - start) >= 4,
    delta: taskbarGroupDragDelta,
    orderFromDisplacement: taskbarGroupOrderFromDisplacement
  });

  it('stays idle under the threshold and ignores other pointers', () => {
    const drag = make();
    drag.begin('a', pointer(10), ['a', 'b', 'c'], rects);
    expect(drag.move(pointer(12, 2))).toBe('ignored');
    expect(drag.move(pointer(12))).toBe('idle');
    expect(drag.started).toBe(false);
    expect(drag.previewOrder(['a', 'b', 'c'])).toEqual(['a', 'b', 'c']);
  });

  it('starts once, then previews and commits the displaced order', () => {
    const drag = make();
    drag.begin('a', pointer(10), ['a', 'b', 'c'], rects);
    expect(drag.move(pointer(20))).toBe('started');
    expect(drag.move(pointer(60))).toBe('dragging');
    expect(drag.previewOrder(['a', 'b', 'c'])).toEqual(['b', 'a', 'c']);
    expect(drag.orderAt(100)).toEqual(['b', 'c', 'a']);
    drag.reset();
    expect(drag.id).toBeNull();
    expect(drag.started).toBe(false);
    expect(drag.pointerId).toBeNull();
  });
});

describe('SearchController selection (FE-17)', () => {
  const make = () => new SearchController({
    refs: new TopBarRefs(),
    closeOtherPanels: async () => undefined,
    revealQuickCommand: async () => undefined,
    openStackPath: async () => undefined,
    openSettings: async () => undefined
  });
  const row = (id: string) => ({ id }) as never;

  it('clamps the selected index when the result list shrinks, without a self-referencing reaction', () => {
    const search = make();
    search.setResults([row('1'), row('2'), row('3')], 'q');
    search.selectedIndex = 2;
    search.setResults([row('1')], 'q');
    expect(search.selectedIndex).toBe(0);
    search.setResults([], '');
    expect(search.selectedIndex).toBe(0);
  });

  it('keeps an in-range selection when results are replaced by a longer list', () => {
    const search = make();
    search.setResults([row('1'), row('2')], 'q');
    search.selectedIndex = 1;
    search.setResults([row('1'), row('2'), row('3')], 'q');
    expect(search.selectedIndex).toBe(1);
  });
});

describe('SearchActivator', () => {
  const activator = (overrides: Record<string, unknown> = {}) => {
    const deps = {
      openWindows: () => [],
      reportFailure: vi.fn(),
      revealQuickCommand: vi.fn(async () => undefined),
      closePanel: vi.fn(async () => undefined),
      loadCatalog: vi.fn(async () => undefined),
      rerunQuery: vi.fn(),
      ...overrides
    };
    return { deps, activator: new SearchActivator(deps as never) };
  };

  it('reports an app result without a launch path instead of leaving a rejection unhandled', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    const { deps, activator: subject } = activator();
    await subject.activate({ id: 'app:x', kind: 'app', providerId: 'apps' } as never);
    expect(deps.reportFailure).toHaveBeenCalledWith('Could not open the result: This app result has no launch path');
    expect(deps.closePanel).not.toHaveBeenCalled();
    error.mockRestore();
  });

  it('hides the search panel without refreshing the catalog for the hide command', async () => {
    const { deps, activator: subject } = activator();
    await subject.activate({ id: 'command:hide-search', kind: 'command', providerId: 'commands' } as never);
    expect(deps.closePanel).toHaveBeenCalledOnce();
    expect(deps.loadCatalog).not.toHaveBeenCalled();
  });
});
