import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { baseOf, calls, emit, overrides, resetHarness, root, setFolder } from '../support/stackSurfaceHarness';

vi.mock('@tauri-apps/api/core', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/event', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/window', async () => import('../support/stackSurfaceHarness'));

import StackPopupSurface from '../../src/components/StackPopupSurface.svelte';

// Stack Browser "Spread" view + Auto/Spread/Details toggle + live type-to-filter. Hook contract (see handoff report):
//   view control   : group "Folder view" of buttons named "Auto view" | "Spread view" | "Details view" (aria-pressed)
//   Spread grid    : [role=grid][aria-label="Folder items"], aria-rowcount=rowsPerColumn, aria-colcount=columns
//   cells          : .stack-spread-cell[role=gridcell][data-stack-entry-path] with aria-selected/rowindex/colindex
//   scroller       : .stack-spread-body (measures width/height; inspector is a sibling, not inside it)
//   inspector      : .stack-spread-inspector ; live region [role=status] "N of M items"
//   view host      : [data-stack-view-host] wraps either view (Auto measures it)
// Details mode = existing StackDetailsGrid ([aria-label="Folder details"]), unchanged.
const CELL_HEIGHT = 30;
const geo = { w: 1000, h: 120 }; // 120 / 30 = 4 rows per column
const MEASURED = '[data-stack-view-host], .stack-spread-body, .details-body';
const docs = `${root}\\docs`;
const FILES = ['alpha.txt', 'apple.md', 'banana.txt', 'berry.txt', 'cherry.txt', 'date.txt', 'elder.txt', 'fig.txt'];

function mockGeometry() {
  const rect = HTMLElement.prototype.getBoundingClientRect;
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
    return this.matches(MEASURED)
      ? { x: 0, y: 0, top: 0, left: 0, right: geo.w, bottom: geo.h, width: geo.w, height: geo.h, toJSON: () => ({}) }
      : rect.call(this);
  });
  const ch = Object.getOwnPropertyDescriptor(Element.prototype, 'clientHeight')!.get!;
  const cw = Object.getOwnPropertyDescriptor(Element.prototype, 'clientWidth')!.get!;
  vi.spyOn(Element.prototype, 'clientHeight', 'get').mockImplementation(function (this: Element) { return this.matches(MEASURED) ? geo.h : ch.call(this); });
  vi.spyOn(Element.prototype, 'clientWidth', 'get').mockImplementation(function (this: Element) { return this.matches(MEASURED) ? geo.w : cw.call(this); });
}
beforeEach(() => {
  resetHarness();
  geo.w = 1000; geo.h = 120;
  setFolder(root, [['docs', 'folder'], ['data', 'folder'], ...FILES.map((name) => [name, 'file'] as [string, 'file'])]);
  setFolder(docs, [['inner.txt', 'file']]);
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} });
});
afterEach(() => vi.unstubAllGlobals());

const pathBox = () => screen.getByRole('textbox', { name: 'Current folder path' }) as HTMLInputElement;
const searchBox = () => screen.getByRole('textbox', { name: 'Search current folder' }) as HTMLInputElement;
const spreadGrid = () => screen.queryByRole('grid', { name: 'Folder items' });
const detailsGrid = () => screen.queryByRole('grid', { name: 'Folder details' });
const cells = () => [...document.querySelectorAll<HTMLElement>('.stack-spread-cell[data-stack-entry-path]')];
const cellNames = () => cells().map((cell) => baseOf(cell.getAttribute('data-stack-entry-path')!));
const detailRows = () => [...document.querySelectorAll<HTMLElement>('[role="row"][data-stack-entry-path]')];
const rowNames = () => detailRows().map((row) => baseOf(row.getAttribute('data-stack-entry-path')!));
const cell = (name: string) => cells().find((c) => baseOf(c.getAttribute('data-stack-entry-path')!) === name)!;
const selectedCells = () => cells().filter((c) => c.getAttribute('aria-selected') === 'true').map((c) => baseOf(c.getAttribute('data-stack-entry-path')!));
const selectedRows = () => detailRows().filter((r) => r.getAttribute('aria-selected') === 'true').map((r) => baseOf(r.getAttribute('data-stack-entry-path')!));
const viewButton = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement;
const pressed = () => ['Auto view', 'Spread view', 'Details view'].filter((n) => viewButton(n).getAttribute('aria-pressed') === 'true');
const tick = () => new Promise<void>((resolve) => window.requestAnimationFrame(() => resolve()));
async function key(k: string, init: KeyboardEventInit = {}, target: Element | Window = document.activeElement ?? window) {
  await fireEvent.keyDown(target, { key: k, ...init });
  await tick();
}
async function open(options: { geometry?: boolean; path?: string } = {}) {
  if (options.geometry !== false) mockGeometry();
  const path = options.path ?? root;
  overrides.set('get_stack_popup_request', () => ({ path, requestId: 'spread-open' }));
  const view = render(StackPopupSurface);
  await waitFor(() => expect(pathBox().value).toBe(path));
  await waitFor(() => expect(spreadGrid() ?? detailsGrid()).not.toBeNull());
  await tick();
  return view;
}
async function openSpread(path?: string) {
  const view = await open({ path });
  await fireEvent.click(viewButton('Spread view'));
  await waitFor(() => expect(cells().length).toBeGreaterThan(0));
  return view;
}
async function focusCell(name: string) {
  await fireEvent.click(cell(name));
  cell(name).focus();
  await tick();
}
const queryText = () => searchBox().value;
const liveText = () => [...document.querySelectorAll('[role="status"]')].map((n) => n.textContent ?? '').join(' | ');

// ------------------------------------------------------------------ view toggle / Auto resolution
it('view control: three named buttons with aria-pressed, Auto pressed by default (target size asserted in the browser spec)', async () => {
  await open();
  expect(screen.getByRole('group', { name: 'Folder view' })).toBeTruthy();
  expect(pressed()).toEqual(['Auto view']);
  await fireEvent.click(viewButton('Details view'));
  expect(pressed()).toEqual(['Details view']);
  await fireEvent.click(viewButton('Spread view'));
  expect(pressed()).toEqual(['Spread view']);
  await fireEvent.click(viewButton('Auto view'));
  expect(pressed()).toEqual(['Auto view']);
});

it('Auto resolves to Spread for a small folder sorted by name that fits the body', async () => {
  await open();
  expect(spreadGrid()).not.toBeNull();
  expect(detailsGrid()).toBeNull();
  expect(cellNames()).toHaveLength(10);
});

it('Auto stays Details when the body is unmeasured (jsdom default keeps every existing Details test valid)', async () => {
  await open({ geometry: false });
  expect(detailsGrid()).not.toBeNull();
  expect(spreadGrid()).toBeNull();
  expect(pressed()).toEqual(['Auto view']);
});

it('Auto resolves to Details when the folder overflows the body horizontally', async () => {
  setFolder(root, Array.from({ length: 200 }, (_, i) => [`file-${String(i).padStart(3, '0')}.txt`, 'file'] as [string, 'file']));
  await open();
  expect(detailsGrid()).not.toBeNull();
  expect(spreadGrid()).toBeNull();
});

it('Auto re-evaluates on resize: shrinking the body flips Spread to Details and growing flips back', async () => {
  await open();
  expect(spreadGrid()).not.toBeNull();
  geo.w = 40;
  window.dispatchEvent(new Event('resize'));
  await waitFor(() => expect(detailsGrid()).not.toBeNull());
  geo.w = 1000;
  window.dispatchEvent(new Event('resize'));
  await waitFor(() => expect(spreadGrid()).not.toBeNull());
});

it('Auto follows Details-header sort: size sort -> Details, name sort -> Spread again; Spread has no columnheaders', async () => {
  await open();
  expect(screen.queryByRole('columnheader')).toBeNull();
  await fireEvent.click(viewButton('Details view'));
  const header = (re: RegExp) => screen.getByRole('columnheader', { name: re });
  await fireEvent.click(within(header(/Size/)).getByRole('button'));
  await fireEvent.click(viewButton('Auto view'));
  expect(detailsGrid()).not.toBeNull();
  expect(spreadGrid()).toBeNull();
  await fireEvent.click(within(header(/Modified/)).getByRole('button'));
  expect(detailsGrid()).not.toBeNull();
  await fireEvent.click(within(header(/Type/)).getByRole('button'));
  await waitFor(() => expect(spreadGrid()).not.toBeNull());
  await fireEvent.click(viewButton('Details view'));
  await fireEvent.click(within(header(/Name/)).getByRole('button'));
  await fireEvent.click(viewButton('Auto view'));
  await waitFor(() => expect(spreadGrid()).not.toBeNull());
});

it('explicit Details/Spread override Auto in both directions and survive navigating into a folder', async () => {
  await open();
  await fireEvent.click(viewButton('Details view'));
  expect(detailsGrid()).not.toBeNull();
  await fireEvent.dblClick(screen.getByText('docs'));
  await waitFor(() => expect(pathBox().value).toBe(docs));
  expect(detailsGrid()).not.toBeNull();
  expect(pressed()).toEqual(['Details view']);
  await emit('stack-popup:open', { path: root, requestId: 'reopen' });
  await waitFor(() => expect(pathBox().value).toBe(root));
  expect(detailsGrid()).not.toBeNull();
  await fireEvent.click(viewButton('Spread view'));
  expect(spreadGrid()).not.toBeNull();
});

it('switching views preserves multi-selection, lead and the search query', async () => {
  await openSpread();
  await fireEvent.click(cell('banana.txt'));
  await fireEvent.click(cell('date.txt'), { ctrlKey: true });
  expect(selectedCells().sort()).toEqual(['banana.txt', 'date.txt']);
  await fireEvent.input(searchBox(), { target: { value: 'a' } });
  await fireEvent.click(viewButton('Details view'));
  expect(searchBox().value).toBe('a');
  expect(selectedRows().sort()).toEqual(['banana.txt', 'date.txt']);
  await fireEvent.click(viewButton('Spread view'));
  expect(searchBox().value).toBe('a');
  expect(selectedCells().sort()).toEqual(['banana.txt', 'date.txt']);
  // lead (date.txt, last ctrl-clicked) is the roving tab stop again
  expect(cell('date.txt').tabIndex).toBe(0);
});

it('no keyboard hint / shortcut legend text exists anywhere in either view', async () => {
  await openSpread();
  for (const mode of ['Spread view', 'Details view', 'Spread view']) {
    await fireEvent.click(viewButton(mode));
    const text = document.body.textContent ?? '';
    for (const forbidden of ['jump a column', 'refines the filter', 'next/previous match', 'Any letter']) expect(text).not.toContain(forbidden);
    expect(document.querySelector('.stack-spread-legend, .stack-spread-hints, [data-stack-spread-hints]')).toBeNull();
  }
});

// ------------------------------------------------------------------ Spread a11y
it('Spread grid: aria rowcount/colcount, rows own gridcells, aria-selected/rowindex/colindex on every cell, no buttons as cells', async () => {
  await openSpread();
  const grid = spreadGrid()!;
  expect(grid.getAttribute('aria-rowcount')).toBe('4');
  expect(grid.getAttribute('aria-colcount')).toBe('3');
  expect(cells()).toHaveLength(10);
  const entries = cells();
  entries.forEach((c, index) => {
    expect(c.getAttribute('role')).toBe('gridcell');
    expect(c.tagName).not.toBe('BUTTON');
    expect(c.getAttribute('aria-selected')).toBe('false');
    expect(c.getAttribute('aria-rowindex')).toBe(String((index % 4) + 1));
    expect(c.getAttribute('aria-colindex')).toBe(String(Math.floor(index / 4) + 1));
    const row = c.closest('[role="row"]');
    expect(row, 'gridcell must be owned by a role=row inside the grid').not.toBeNull();
    expect(grid.contains(row)).toBe(true);
  });
  expect(document.querySelectorAll('button[role="row"], button[role="gridcell"]')).toHaveLength(0);
  // data hooks for drag/hit-testing
  expect(entries.every((c) => c.getAttribute('data-stack-entry-path')?.startsWith(root))).toBe(true);
});

it('Spread grid exposes exactly one tab stop: first cell by default, the lead cell after selection', async () => {
  await openSpread();
  const stops = () => cells().filter((c) => c.tabIndex >= 0).length + (spreadGrid()!.tabIndex >= 0 ? 1 : 0);
  expect(stops()).toBe(1);
  expect(cells()[0].tabIndex).toBe(0);
  expect(spreadGrid()!.tabIndex).toBe(-1);
  await fireEvent.click(cell('cherry.txt'));
  expect(stops()).toBe(1);
  expect(cell('cherry.txt').tabIndex).toBe(0);
  expect(cells().filter((c) => c.tabIndex === 0)).toHaveLength(1);
});

it('empty folder: no cells, the grid itself is the tab stop', async () => {
  setFolder(root, []);
  mockGeometry();
  overrides.set('get_stack_popup_request', () => ({ path: root, requestId: 'empty' }));
  render(StackPopupSurface);
  await waitFor(() => expect(pathBox().value).toBe(root));
  await fireEvent.click(viewButton('Spread view'));
  await waitFor(() => expect(spreadGrid()).not.toBeNull());
  expect(cells()).toHaveLength(0);
  expect(spreadGrid()!.tabIndex).toBe(0);
});

it('focus follows keyboard selection only when focus is already in the Spread body', async () => {
  await openSpread();
  await focusCell('alpha.txt'); // flow order is folders first: data, docs, alpha, apple ...
  const order = cellNames();
  await key('ArrowDown');
  expect(document.activeElement).toBe(cell(order[order.indexOf('alpha.txt') + 1]));
  // focus outside the body: selection moves, focus does not get stolen
  searchBox().focus();
  const before = document.activeElement;
  await fireEvent.keyDown(window, { key: 'ArrowDown' });
  await tick();
  expect(document.activeElement).toBe(before);
});

// ------------------------------------------------------------------ Spread keyboard (column-major, 4 rows / column)
// order (folders first): 0 data 1 docs 2 alpha 3 apple | 4 banana 5 berry 6 cherry 7 date | 8 elder 9 fig
it('flow order is folders first then name, filled top-to-bottom then next column', async () => {
  await openSpread();
  expect(cellNames()).toEqual(['data', 'docs', 'alpha.txt', 'apple.md', 'banana.txt', 'berry.txt', 'cherry.txt', 'date.txt', 'elder.txt', 'fig.txt']);
});

it('ArrowDown/ArrowUp walk flow order and cross column boundaries', async () => {
  await openSpread();
  await focusCell('apple.md');
  await key('ArrowDown');
  expect(selectedCells()).toEqual(['banana.txt']);
  await key('ArrowUp');
  await key('ArrowUp');
  expect(selectedCells()).toEqual(['alpha.txt']);
});

it('ArrowRight/ArrowLeft jump a column on the same row and clamp to the last item', async () => {
  await openSpread();
  await focusCell('docs'); // row 1, col 0
  await key('ArrowRight');
  expect(selectedCells()).toEqual(['berry.txt']);
  await key('ArrowRight');
  expect(selectedCells()).toEqual(['fig.txt']);
  await key('ArrowRight');
  expect(selectedCells()).toEqual(['fig.txt']); // last column: stay
  await key('ArrowLeft');
  expect(selectedCells()).toEqual(['berry.txt']);
  await key('ArrowLeft');
  await key('ArrowLeft');
  expect(selectedCells()).toEqual(['docs']);
  await focusCell('date.txt'); // row 3, col 1 -> col 2 has no row 3: clamp to last item
  await key('ArrowRight');
  expect(selectedCells()).toEqual(['fig.txt']);
});

it('Home/End and PageDown/PageUp (one column-height = rows per column) with clamping', async () => {
  await openSpread();
  await focusCell('cherry.txt');
  await key('Home');
  expect(selectedCells()).toEqual(['data']);
  await key('End');
  expect(selectedCells()).toEqual(['fig.txt']);
  await key('Home');
  await key('PageDown');
  expect(selectedCells()).toEqual(['banana.txt']);
  await key('PageDown');
  await key('PageDown');
  expect(selectedCells()).toEqual(['fig.txt']); // 8 -> clamp to last
  await key('PageUp');
  expect(selectedCells()).toEqual(['berry.txt']); // index 9 - 4 = 5
});

it('with no selection ArrowDown selects the first item', async () => {
  await openSpread();
  expect(selectedCells()).toEqual([]);
  await key('ArrowDown', {}, window);
  expect(selectedCells()).toEqual(['data']);
});

it('with no selection ArrowUp selects the last item', async () => {
  await openSpread();
  await key('ArrowUp', {}, window);
  expect(selectedCells()).toEqual(['fig.txt']);
});

it('inspector with nothing selected shows the item count; with a lead it describes the lead', async () => {
  await openSpread();
  const inspector = () => document.querySelector('.stack-spread-inspector')!.textContent ?? '';
  expect(inspector()).toContain('10 items');
  await fireEvent.click(cell('alpha.txt'));
  expect(inspector()).toContain('alpha.txt');
  expect(inspector()).not.toContain('10 items');
});

it('Shift+Arrow extends a flow-order range from the anchor (right jumps a whole column)', async () => {
  await openSpread();
  await focusCell('docs'); // index 1
  await key('ArrowRight', { shiftKey: true }); // lead -> index 5
  expect(selectedCells().sort()).toEqual(['alpha.txt', 'apple.md', 'banana.txt', 'berry.txt', 'docs']); // indexes 1..5
  await key('ArrowDown', { shiftKey: true }); // lead -> index 6
  expect(selectedCells()).toHaveLength(6);
  await key('End', { shiftKey: true });
  expect(selectedCells()).toHaveLength(9); // 1..9
});

it('Ctrl+A selects everything in Spread; Enter opens the lead folder', async () => {
  await openSpread();
  await focusCell('banana.txt');
  await key('a', { ctrlKey: true });
  expect(selectedCells()).toHaveLength(10);
  await focusCell('docs');
  await key('Enter');
  await waitFor(() => expect(pathBox().value).toBe(docs));
});

it('Spread keys do not leak into Details: Details ArrowRight/PageDown keep row semantics', async () => {
  await open();
  await fireEvent.click(viewButton('Details view'));
  await fireEvent.click(detailRows()[0]);
  await key('PageDown', {}, window);
  expect(selectedRows()).toEqual([rowNames()[Math.min(10, rowNames().length - 1)]]);
});

// ------------------------------------------------------------------ live type-to-filter (Spread)
it('typing printable characters in the Spread grid appends to the folder search query and reflows the cells; focus stays in the grid', async () => {
  await openSpread();
  await focusCell('alpha.txt');
  await key('b');
  expect(queryText()).toBe('b');
  expect(cellNames()).toEqual(['banana.txt', 'berry.txt']);
  await key('e');
  expect(queryText()).toBe('be');
  expect(cellNames()).toEqual(['berry.txt']);
  expect(spreadGrid()!.contains(document.activeElement)).toBe(true);
  expect(document.activeElement).not.toBe(searchBox());
});

it('type-to-filter does NOT run type-to-select: the non-matching lead is replaced by the first match', async () => {
  await openSpread();
  await focusCell('cherry.txt');
  await key('b'); // cherry filtered out -> first match selected
  expect(cellNames()).toEqual(['banana.txt', 'berry.txt']);
  expect(selectedCells()).toEqual(['banana.txt']);
  expect(cell('banana.txt').tabIndex).toBe(0);
});

it('a lead that still matches stays selected while the filter narrows', async () => {
  await openSpread();
  await focusCell('berry.txt');
  await key('b');
  expect(selectedCells()).toEqual(['berry.txt']);
});

it('match highlight: the matched substring of each name is wrapped in <mark>; count shown in the inspector and live region', async () => {
  await openSpread();
  await focusCell('alpha.txt');
  for (const ch of 'an') await key(ch);
  expect(cellNames()).toEqual(['banana.txt']);
  const marks = [...cell('banana.txt').querySelectorAll('mark')];
  expect(marks.map((m) => m.textContent)).toEqual(['an']);
  expect(cell('banana.txt').textContent).toContain('banana.txt');
  expect(liveText()).toContain('1 of 10 items');
  const inspector = document.querySelector('.stack-spread-inspector')!;
  expect(inspector.textContent).toContain('banana.txt'); // lead selected -> inspector describes the lead
});

it('Backspace in the grid edits the query while non-empty, otherwise keeps navigating to the parent folder', async () => {
  await openSpread(docs);
  expect(pathBox().value).toBe(docs);
  await focusCell('inner.txt');
  await key('i');
  await key('n');
  expect(queryText()).toBe('in');
  await key('Backspace');
  expect(queryText()).toBe('i');
  expect(pathBox().value).toBe(docs);
  await key('Backspace');
  expect(queryText()).toBe('');
  expect(pathBox().value).toBe(docs);
  await key('Backspace');
  await waitFor(() => expect(pathBox().value).toBe(root));
});

it('Escape in the grid clears a non-empty query without closing; with an empty query it falls back to closing the popup', async () => {
  await openSpread();
  await focusCell('alpha.txt');
  await key('b');
  await key('e');
  expect(queryText()).toBe('be');
  await key('Escape');
  expect(queryText()).toBe('');
  expect(cellNames()).toHaveLength(10);
  expect(calls('hide_stack_popup')).toHaveLength(0);
  await key('Escape');
  await waitFor(() => expect(calls('hide_stack_popup').length).toBeGreaterThan(0));
});

it('Enter opens the lead after filtering to a folder', async () => {
  await openSpread();
  await focusCell('alpha.txt');
  for (const ch of 'doc') await key(ch);
  expect(cellNames()).toEqual(['docs']);
  expect(selectedCells()).toEqual(['docs']);
  await key('Enter');
  await waitFor(() => expect(pathBox().value).toBe(docs));
});

it('modifier chords and non-printable keys never reach the query', async () => {
  await openSpread();
  await focusCell('alpha.txt');
  await key('c', { ctrlKey: true });
  await key('x', { metaKey: true });
  await key('v', { altKey: true });
  await key('F5');
  await key('Tab');
  expect(queryText()).toBe('');
  expect(cellNames()).toHaveLength(10);
});

it('typing in the toolbar search input still edits the same query (no double append) and filters Spread', async () => {
  await openSpread();
  searchBox().focus();
  await fireEvent.input(searchBox(), { target: { value: 'fi' } });
  expect(cellNames()).toEqual(['fig.txt']);
  await fireEvent.keyDown(searchBox(), { key: 'g' });
  expect(queryText()).toBe('fi');
});

it('no match: zero cells, grid becomes the tab stop, live region says 0 of N', async () => {
  await openSpread();
  await fireEvent.input(searchBox(), { target: { value: 'zzz' } });
  expect(cells()).toHaveLength(0);
  expect(spreadGrid()!.tabIndex).toBe(0);
  expect(liveText()).toContain('0 of 10 items');
});

it('Details mode keeps type-to-select and does NOT write the search query', async () => {
  await open();
  await fireEvent.click(viewButton('Details view'));
  await key('b', {}, window);
  expect(selectedRows()).toEqual(['banana.txt']);
  expect(queryText()).toBe('');
  expect(rowNames()).toHaveLength(10);
});

// ------------------------------------------------------------------ Spread pointer
it('click selects, ctrl-click toggles, shift-click selects a flow-order range', async () => {
  await openSpread();
  await fireEvent.click(cell('alpha.txt'));
  expect(selectedCells()).toEqual(['alpha.txt']);
  await fireEvent.click(cell('cherry.txt'), { ctrlKey: true });
  expect(selectedCells().sort()).toEqual(['alpha.txt', 'cherry.txt']);
  await fireEvent.click(cell('cherry.txt'), { ctrlKey: true });
  expect(selectedCells()).toEqual(['alpha.txt']);
  // Details semantics: shift-click after a ctrl-deselect ranges from the remaining anchor; start from a plain click.
  await fireEvent.click(cell('alpha.txt'));
  await fireEvent.click(cell('berry.txt'), { shiftKey: true });
  expect(selectedCells().sort()).toEqual(['alpha.txt', 'apple.md', 'banana.txt', 'berry.txt']);
});

it('double-click opens a folder cell; context menu on a cell selects it and opens the row menu', async () => {
  await openSpread();
  await fireEvent.contextMenu(cell('docs'));
  expect(selectedCells()).toEqual(['docs']);
  expect((await screen.findAllByRole('menuitem')).length).toBeGreaterThan(0);
  await fireEvent.keyDown(window, { key: 'Escape' });
  await fireEvent.dblClick(cell('docs'));
  await waitFor(() => expect(pathBox().value).toBe(docs));
});

it('background context menu works on Spread empty space', async () => {
  await openSpread();
  await fireEvent.contextMenu(spreadGrid()!);
  expect((await screen.findAllByRole('menuitem')).length).toBeGreaterThan(0);
});

it('cells carry folder/file distinction (full name is shown by the hover card, no native title)', async () => {
  await openSpread();
  expect(cell('docs').classList.contains('folder') || cell('docs').getAttribute('data-kind') === 'folder').toBe(true);
  expect(cell('alpha.txt').classList.contains('folder') || cell('alpha.txt').getAttribute('data-kind') === 'folder').toBe(false);
});

// ------------------------------------------------------------------ large folder, explicit Spread (column virtualization)
it('explicit Spread over a 1000-entry folder renders a bounded number of cells and still exposes the true totals', async () => {
  setFolder(root, Array.from({ length: 1000 }, (_, i) => [`item-${String(i).padStart(4, '0')}.txt`, 'file'] as [string, 'file']));
  await open();
  await fireEvent.click(viewButton('Spread view'));
  await waitFor(() => expect(cells().length).toBeGreaterThan(0));
  expect(cells().length).toBeLessThan(200);
  expect(spreadGrid()!.getAttribute('aria-rowcount')).toBe('4');
  expect(Number(spreadGrid()!.getAttribute('aria-colcount'))).toBeGreaterThanOrEqual(250);
  // scrolling horizontally swaps the rendered columns
  const body = document.querySelector<HTMLElement>('.stack-spread-body')!;
  const first = cellNames()[0];
  body.scrollLeft = 20000;
  await fireEvent.scroll(body);
  await tick();
  await waitFor(() => expect(cellNames()[0]).not.toBe(first));
  expect(cells().length).toBeLessThan(200);
  // End key reaches the true last item even though it is virtualized away
  await key('End', {}, window);
  await tick();
  await waitFor(() => expect(selectedCells()).toEqual(['item-0999.txt']));
  expect(CELL_HEIGHT).toBe(30);
});
