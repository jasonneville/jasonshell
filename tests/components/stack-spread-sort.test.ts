import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { baseOf, overrides, resetHarness, root, setFolder } from '../support/stackSurfaceHarness';

vi.mock('@tauri-apps/api/core', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/event', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/window', async () => import('../support/stackSurfaceHarness'));

import StackPopupSurface from '../../src/components/StackPopupSurface.svelte';

// Spread sort control (RED until implemented). Hook contract:
//   group   : role=group, aria-label="Sort by", inside the Spread view (absent in Details)
//   buttons : <button type=button> Name | Type | Size | Modified; accessible name STARTS WITH the label
//             (may append ", ascending"/", descending" on the active one); aria-pressed true only on the active column
//   active  : visible text contains the same indicator glyph Details uses (↑ asc / ↓ desc) and the accessible name
//             or title contains "ascending"/"descending"
//   state   : shared with Details (updateStackSort): same order as Details, aria-sort on Details headers
//   Auto    : a Spread-bar choice of size/modified keeps Spread (fit test still applies); explicit mode resets that
const MEASURED = '[data-stack-view-host], .stack-spread-body, .details-body';
const geo = { w: 1000, h: 120 };
const docs = `${root}\\docs`;
// name, kind, size: size order small < mid < big; name order big < mid < small < zeta? (alphabetical below)
const FILES: Array<[string, 'file', number]> = [['mid.txt', 'file', 500], ['big.md', 'file', 900], ['small.txt', 'file', 10], ['tiny.bin', 'file', 5]];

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
  setFolder(root, [['docs', 'folder'], ['data', 'folder'], ...FILES]);
  setFolder(docs, [['inner.txt', 'file']]);
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} });
});
afterEach(() => vi.unstubAllGlobals());

const pathBox = () => screen.getByRole('textbox', { name: 'Current folder path' }) as HTMLInputElement;
const searchBox = () => screen.getByRole('textbox', { name: 'Search current folder' }) as HTMLInputElement;
const spreadGrid = () => screen.queryByRole('grid', { name: 'Folder items' });
const detailsGrid = () => screen.queryByRole('grid', { name: 'Folder details' });
const cells = () => [...document.querySelectorAll<HTMLElement>('.stack-spread-cell[data-stack-entry-path]')];
const cellNames = () => cells().map((c) => baseOf(c.getAttribute('data-stack-entry-path')!));
const fileNames = () => cellNames().filter((n) => n.includes('.'));
const detailRows = () => [...document.querySelectorAll<HTMLElement>('[role="row"][data-stack-entry-path]')];
const rowNames = () => detailRows().map((r) => baseOf(r.getAttribute('data-stack-entry-path')!));
const viewButton = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement;
const tick = () => new Promise<void>((resolve) => window.requestAnimationFrame(() => resolve()));
const sortGroup = () => screen.getByRole('group', { name: 'Sort by' });
const sortBtn = (label: string) => within(sortGroup()).getByRole('button', { name: new RegExp(`^${label}\\b`) }) as HTMLButtonElement;
const pressedSorts = () => ['Name', 'Type', 'Size', 'Modified'].filter((l) => sortBtn(l).getAttribute('aria-pressed') === 'true');
const header = (re: RegExp) => screen.getByRole('columnheader', { name: re });

async function open() {
  mockGeometry();
  overrides.set('get_stack_popup_request', () => ({ path: root, requestId: 'sort-open' }));
  const view = render(StackPopupSurface);
  await waitFor(() => expect(pathBox().value).toBe(root));
  await waitFor(() => expect(spreadGrid() ?? detailsGrid()).not.toBeNull());
  await tick();
  return view;
}
async function openSpread() {
  const view = await open();
  await fireEvent.click(viewButton('Spread view'));
  await waitFor(() => expect(cells().length).toBeGreaterThan(0));
  return view;
}

it('Spread shows a "Sort by" group with Name/Type/Size/Modified buttons; Name active+ascending by default', async () => {
  await openSpread();
  expect(within(sortGroup()).getAllByRole('button')).toHaveLength(4);
  expect(within(sortGroup()).getAllByRole('button').map((b) => b.tagName)).toEqual(['BUTTON', 'BUTTON', 'BUTTON', 'BUTTON']);
  expect(pressedSorts()).toEqual(['Name']);
  for (const l of ['Type', 'Size', 'Modified']) expect(sortBtn(l).getAttribute('aria-pressed')).toBe('false');
  expect(sortBtn('Name').textContent).toContain('↑');
  expect(`${sortBtn('Name').getAttribute('aria-label') ?? ''} ${sortBtn('Name').title}`).toMatch(/ascending/i);
  expect(sortBtn('Size').textContent).not.toMatch(/[↑↓]/);
});

it('the sort group exists only in Spread and Spread still has no columnheaders', async () => {
  await openSpread();
  expect(screen.queryByRole('columnheader')).toBeNull();
  await fireEvent.click(viewButton('Details view'));
  expect(screen.queryByRole('group', { name: 'Sort by' })).toBeNull();
  expect(screen.getAllByRole('columnheader').length).toBe(4);
});

it('clicking Size re-sorts cells ascending (folders first), clicking again flips to descending', async () => {
  await openSpread();
  await fireEvent.click(sortBtn('Size'));
  expect(pressedSorts()).toEqual(['Size']);
  expect(sortBtn('Size').textContent).toContain('↑');
  expect(cellNames().slice(0, 2).sort()).toEqual(['data', 'docs']);
  expect(fileNames()).toEqual(['tiny.bin', 'small.txt', 'mid.txt', 'big.md']);
  await fireEvent.click(sortBtn('Size'));
  expect(pressedSorts()).toEqual(['Size']);
  expect(sortBtn('Size').textContent).toContain('↓');
  expect(`${sortBtn('Size').getAttribute('aria-label') ?? ''} ${sortBtn('Size').title}`).toMatch(/descending/i);
  expect(cellNames().slice(0, 2).sort()).toEqual(['data', 'docs']);
  expect(fileNames()).toEqual(['big.md', 'mid.txt', 'small.txt', 'tiny.bin']);
});

it('Type and Name sorts match the order Details uses', async () => {
  await openSpread();
  await fireEvent.click(sortBtn('Type'));
  expect(pressedSorts()).toEqual(['Type']);
  const spreadOrder = cellNames();
  await fireEvent.click(viewButton('Details view'));
  expect(rowNames()).toEqual(spreadOrder);
  await fireEvent.click(viewButton('Spread view'));
  await fireEvent.click(sortBtn('Name'));
  await fireEvent.click(sortBtn('Name')); // desc
  const desc = cellNames();
  await fireEvent.click(viewButton('Details view'));
  expect(rowNames()).toEqual(desc);
});

it('Modified sort activates the Modified button and matches Details order', async () => {
  await openSpread();
  await fireEvent.click(sortBtn('Modified'));
  expect(pressedSorts()).toEqual(['Modified']);
  const order = cellNames();
  await fireEvent.click(viewButton('Details view'));
  expect(rowNames()).toEqual(order);
});

it('sort state is shared with Details headers in both directions', async () => {
  await openSpread();
  await fireEvent.click(sortBtn('Size'));
  await fireEvent.click(sortBtn('Size'));
  await fireEvent.click(viewButton('Details view'));
  expect(header(/Size/).getAttribute('aria-sort')).toBe('descending');
  expect(header(/Name/).getAttribute('aria-sort')).toBe('none');
  await fireEvent.click(within(header(/Modified/)).getByRole('button'));
  await fireEvent.click(viewButton('Spread view'));
  expect(pressedSorts()).toEqual(['Modified']);
  expect(sortBtn('Modified').textContent).toContain('↑');
});

it('sorting from the sort bar keeps the selection and the search filter', async () => {
  await openSpread();
  await fireEvent.input(searchBox(), { target: { value: '.' } });
  await fireEvent.click(document.querySelector<HTMLElement>('.stack-spread-cell[data-stack-entry-path$="mid.txt"]')!);
  await fireEvent.click(sortBtn('Size'));
  expect(searchBox().value).toBe('.');
  expect(fileNames()).toEqual(['tiny.bin', 'small.txt', 'mid.txt', 'big.md']);
  expect(document.querySelector('.stack-spread-cell[aria-selected="true"]')?.getAttribute('data-stack-entry-path')).toMatch(/mid\.txt$/);
});

// ------------------------------------------------------------------ Auto
it('Auto: choosing Size or Modified in the Spread bar keeps Spread; Details headers still send Auto to Details', async () => {
  await open();
  expect(spreadGrid()).not.toBeNull();
  await fireEvent.click(sortBtn('Size'));
  expect(spreadGrid()).not.toBeNull();
  expect(detailsGrid()).toBeNull();
  expect(viewButton('Auto view').getAttribute('aria-pressed')).toBe('true');
  await fireEvent.click(sortBtn('Modified'));
  expect(spreadGrid()).not.toBeNull();
  expect(detailsGrid()).toBeNull();
  await fireEvent.click(sortBtn('Type'));
  expect(spreadGrid()).not.toBeNull();
  // Details header path unchanged: explicit Details, header Size, back to Auto -> Details
  await fireEvent.click(viewButton('Details view'));
  await fireEvent.click(within(header(/Size/)).getByRole('button'));
  await fireEvent.click(viewButton('Auto view'));
  expect(detailsGrid()).not.toBeNull();
  expect(spreadGrid()).toBeNull();
});

it('Auto with a Spread-bar Size sort still falls back to Details when the folder overflows, and returns when it fits', async () => {
  await open();
  await fireEvent.click(sortBtn('Size'));
  expect(spreadGrid()).not.toBeNull();
  geo.w = 40;
  window.dispatchEvent(new Event('resize'));
  await waitFor(() => expect(detailsGrid()).not.toBeNull());
  geo.w = 1000;
  window.dispatchEvent(new Event('resize'));
  await waitFor(() => expect(spreadGrid()).not.toBeNull());
  expect(pressedSorts()).toEqual(['Size']);
});

it('choosing an explicit view mode resets the Spread-bar bypass (Auto + size sort then resolves to Details)', async () => {
  await open();
  await fireEvent.click(sortBtn('Size'));
  expect(spreadGrid()).not.toBeNull();
  await fireEvent.click(viewButton('Details view'));
  expect(detailsGrid()).not.toBeNull();
  await fireEvent.click(viewButton('Auto view'));
  expect(detailsGrid()).not.toBeNull();
  expect(spreadGrid()).toBeNull();
});

// ------------------------------------------------------------------ keyboard
it('typing printable keys (and Space) on a focused sort button never appends to the folder search', async () => {
  await openSpread();
  sortBtn('Size').focus();
  for (const k of ['x', 'a', ' ']) await fireEvent.keyDown(sortBtn('Size'), { key: k });
  await tick();
  expect(searchBox().value).toBe('');
  expect(cells().length).toBe(6);
  expect(document.activeElement).toBe(sortBtn('Size'));
});

it('Enter/Space keydown on a focused sort button does not activate the selected entry (no folder navigation)', async () => {
  await openSpread();
  await fireEvent.click(document.querySelector<HTMLElement>('.stack-spread-cell[data-stack-entry-path$="docs"]')!);
  sortBtn('Type').focus();
  await fireEvent.keyDown(sortBtn('Type'), { key: 'Enter' });
  await fireEvent.keyDown(sortBtn('Type'), { key: ' ' });
  await tick();
  expect(pathBox().value).toBe(root);
});

it('Spread sort buttons are not tab stops in the cell roving group: exactly one cell tab stop, grid stays -1', async () => {
  await openSpread();
  const stops = cells().filter((c) => c.tabIndex >= 0);
  expect(stops).toHaveLength(1);
  expect(spreadGrid()!.tabIndex).toBe(-1);
  await fireEvent.click(sortBtn('Size'));
  expect(cells().filter((c) => c.tabIndex >= 0)).toHaveLength(1);
  expect(sortGroup().closest('[role="grid"]')).toBeNull(); // chrome, not a grid descendant
  for (const l of ['Name', 'Type', 'Size', 'Modified']) expect(sortBtn(l).tabIndex).toBeGreaterThanOrEqual(0);
});

// ------------------------------------------------------------------ stale bypass regression (RED until fixed)
// The Spread-bar bypass must only cover the last sort that came from the Spread bar. Any later Details-header
// sort clears it, so size/modified gate Auto out of Spread again once the folder fits.
async function overflowThenDetails() {
  await open();
  await fireEvent.click(sortBtn('Size')); // Spread bar, bypass on
  expect(spreadGrid()).not.toBeNull();
  geo.w = 40;
  window.dispatchEvent(new Event('resize'));
  await waitFor(() => expect(detailsGrid()).not.toBeNull());
}
async function fitAgainStaysDetails() {
  geo.w = 1000;
  window.dispatchEvent(new Event('resize'));
  await tick(); await tick();
  expect(detailsGrid()).not.toBeNull();
  expect(spreadGrid()).toBeNull();
  expect(viewButton('Auto view').getAttribute('aria-pressed')).toBe('true');
}

it('stale bypass: Spread-bar Size -> overflow -> Details Name then Size header -> fits again -> Auto stays Details', async () => {
  await overflowThenDetails();
  await fireEvent.click(within(header(/Name/)).getByRole('button'));
  await fireEvent.click(within(header(/Size/)).getByRole('button'));
  await fitAgainStaysDetails();
});

it('stale bypass: Spread-bar Size -> overflow -> Details Modified header -> fits again -> Auto stays Details', async () => {
  await overflowThenDetails();
  await fireEvent.click(within(header(/Modified/)).getByRole('button'));
  await fitAgainStaysDetails();
});
