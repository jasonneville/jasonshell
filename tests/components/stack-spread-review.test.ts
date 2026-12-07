import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { argsOf, baseOf, calls, join, overrides, resetHarness, root, setFolder } from '../support/stackSurfaceHarness';

vi.mock('@tauri-apps/api/core', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/event', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/window', async () => import('../support/stackSurfaceHarness'));

import StackPopupSurface from '../../src/components/StackPopupSurface.svelte';

// Review regressions for the Spread view (hidden selection, AltGr, toggle Enter, Auto latch, scrollbar rows, first paint).
// Hook contract: see tests/components/stack-spread-view.test.ts.
const geo = { w: 1000, h: 120, spreadClientH: null as number | null };
const MEASURED = '[data-stack-view-host], .stack-spread-body, .details-body';
function mockGeometry() {
  const rect = HTMLElement.prototype.getBoundingClientRect;
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
    return this.matches(MEASURED) ? { x: 0, y: 0, top: 0, left: 0, right: geo.w, bottom: geo.h, width: geo.w, height: geo.h, toJSON: () => ({}) } : rect.call(this);
  });
  const ch = Object.getOwnPropertyDescriptor(Element.prototype, 'clientHeight')!.get!;
  const cw = Object.getOwnPropertyDescriptor(Element.prototype, 'clientWidth')!.get!;
  vi.spyOn(Element.prototype, 'clientHeight', 'get').mockImplementation(function (this: Element) {
    if (this.matches('.stack-spread-body') && geo.spreadClientH !== null) return geo.spreadClientH;
    return this.matches(MEASURED) ? geo.h : ch.call(this);
  });
  vi.spyOn(Element.prototype, 'clientWidth', 'get').mockImplementation(function (this: Element) { return this.matches(MEASURED) ? geo.w : cw.call(this); });
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (this: HTMLElement) { return this.matches(MEASURED) ? geo.h : 0; });
}
const FILES = ['alpha.txt', 'apple.md', 'banana.txt', 'berry.txt', 'cherry.txt', 'date.txt', 'elder.txt', 'fig.txt'];
beforeEach(() => {
  resetHarness(); geo.w = 1000; geo.h = 120; geo.spreadClientH = null;
  setFolder(root, [['docs', 'folder'], ['data', 'folder'], ...FILES.map((n) => [n, 'file'] as [string, 'file'])]);
  setFolder(`${root}\\docs`, [['inner.txt', 'file']]);
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} });
});
afterEach(() => vi.unstubAllGlobals());

const pathBox = () => screen.getByRole('textbox', { name: 'Current folder path' }) as HTMLInputElement;
const searchBox = () => screen.getByRole('textbox', { name: 'Search current folder' }) as HTMLInputElement;
const spreadGrid = () => screen.queryByRole('grid', { name: 'Folder items' });
const detailsGrid = () => screen.queryByRole('grid', { name: 'Folder details' });
const cells = () => [...document.querySelectorAll<HTMLElement>('.stack-spread-cell[data-stack-entry-path]')];
const cellNames = () => cells().map((c) => baseOf(c.dataset.stackEntryPath!));
const cell = (n: string) => cells().find((c) => baseOf(c.dataset.stackEntryPath!) === n)!;
const selectedCells = () => cells().filter((c) => c.getAttribute('aria-selected') === 'true').map((c) => baseOf(c.dataset.stackEntryPath!));
const viewButton = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement;
const tick = () => new Promise<void>((r) => window.requestAnimationFrame(() => r()));
async function key(k: string, init: KeyboardEventInit = {}, target: Element | Window = document.activeElement ?? window) {
  await fireEvent.keyDown(target, { key: k, ...init });
  await tick();
}
async function open(path = root) {
  mockGeometry();
  overrides.set('get_stack_popup_request', () => ({ path, requestId: 'review' }));
  const view = render(StackPopupSurface);
  await waitFor(() => expect(pathBox().value).toBe(path));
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
async function focusCell(name: string) { await fireEvent.click(cell(name)); cell(name).focus(); await tick(); }
const inspector = () => document.querySelector('.stack-spread-inspector')?.textContent ?? '';

// 1 ------------------------------------------------------------------ hidden selection pruned by the filter
async function selectBananaAndBerry() {
  await fireEvent.click(cell('banana.txt'));
  await fireEvent.click(cell('berry.txt'), { ctrlKey: true });
  expect(selectedCells().sort()).toEqual(['banana.txt', 'berry.txt']);
  cell('berry.txt').focus();
}
it('grid-typed filter that hides B prunes the selection to A only (cells and inspector)', async () => {
  await openSpread();
  await selectBananaAndBerry();
  for (const ch of 'ban') await key(ch);
  expect(cellNames()).toEqual(['banana.txt']);
  expect(selectedCells()).toEqual(['banana.txt']);
  expect(inspector()).toContain('banana.txt');
  expect(inspector()).not.toMatch(/\b2 selected|2 items selected/i);
});
it('Ctrl+C after the pruning copies only the visible selected path', async () => {
  await openSpread();
  await selectBananaAndBerry();
  for (const ch of 'ban') await key(ch);
  await key('c', { ctrlKey: true });
  await waitFor(() => expect(calls('copy_stack_items').length).toBe(1));
  expect(argsOf('copy_stack_items')[0].paths).toEqual([join(root, 'banana.txt')]);
});
it('Delete after the pruning confirms and deletes only the visible selected path', async () => {
  await openSpread();
  await selectBananaAndBerry();
  for (const ch of 'ban') await key(ch);
  await key('Delete');
  const dialog = await screen.findByRole('alertdialog');
  expect(dialog.textContent).toContain('Delete banana.txt?');
  await fireEvent.click(within(dialog).getByRole('button', { name: 'Delete' }));
  await waitFor(() => expect(calls('delete_stack_items').length).toBe(1));
  expect(argsOf('delete_stack_items')[0].paths).toEqual([join(root, 'banana.txt')]);
});
it('the toolbar-input filter prunes hidden selection the same way (and Ctrl+C acts on the survivor)', async () => {
  await openSpread();
  await selectBananaAndBerry();
  await fireEvent.input(searchBox(), { target: { value: 'ban' } });
  expect(cellNames()).toEqual(['banana.txt']);
  expect(selectedCells()).toEqual(['banana.txt']);
  await fireEvent.click(cell('banana.txt'));
  cell('banana.txt').focus();
  await key('c', { ctrlKey: true });
  await waitFor(() => expect(calls('copy_stack_items').length).toBe(1));
  expect(argsOf('copy_stack_items')[0].paths).toEqual([join(root, 'banana.txt')]);
});

// 2 ------------------------------------------------------------------ AltGr
it.each(['@', '€'])('AltGr character %s (ctrl+alt with AltGraph state) is appended to the query', async (ch) => {
  await openSpread();
  await focusCell('alpha.txt');
  await key(ch, { ctrlKey: true, altKey: true, modifierAltGraph: true });
  expect(searchBox().value).toBe(ch);
});
it('plain Ctrl+letter and Alt+letter without AltGraph are never appended', async () => {
  await openSpread();
  await focusCell('alpha.txt');
  await key('b', { ctrlKey: true });
  await key('b', { ctrlKey: true, altKey: true });
  await key('b', { altKey: true });
  expect(searchBox().value).toBe('');
});

// 3 ------------------------------------------------------------------ Enter on the view toggle
it.each([['Details view', 'Folder details'], ['Spread view', 'Folder items']])('Enter on the focused "%s" button never activates the selected entry', async (label) => {
  await openSpread();
  await fireEvent.click(cell('docs'));
  const button = viewButton(label);
  button.focus();
  const event = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true });
  button.dispatchEvent(event);
  await tick();
  expect(pathBox().value).toBe(root);
  expect(calls('open_stack_item')).toHaveLength(0);
  expect(event.defaultPrevented, 'native button activation must not be cancelled').toBe(false);
  await fireEvent.click(button); // what the browser does after Enter on a button
  await waitFor(() => expect(screen.queryByRole('grid', { name: label === 'Details view' ? 'Folder details' : 'Folder items' })).not.toBeNull());
  expect(pathBox().value).toBe(root);
  expect(calls('open_stack_item')).toHaveLength(0);
});

// 4 ------------------------------------------------------------------ Auto latch
function bigFolder() {
  setFolder(root, [...Array.from({ length: 200 }, (_, i) => [`file-${String(i).padStart(3, '0')}.txt`, 'file'] as [string, 'file']), ['zed-1.txt', 'file'], ['zed-2.txt', 'file']]);
}
it('toolbar query that flips Auto Details -> Spread selects the top match', async () => {
  bigFolder();
  await open();
  expect(detailsGrid()).not.toBeNull();
  await fireEvent.input(searchBox(), { target: { value: 'zed' } });
  await waitFor(() => expect(spreadGrid()).not.toBeNull());
  expect(cellNames()).toEqual(['zed-1.txt', 'zed-2.txt']);
  await waitFor(() => expect(selectedCells()).toEqual(['zed-1.txt']));
});
it('Auto stays Spread while the grid-focused query is being edited back to a non-fitting result set', async () => {
  bigFolder();
  await open();
  await fireEvent.input(searchBox(), { target: { value: 'zed' } });
  await waitFor(() => expect(spreadGrid()).not.toBeNull());
  await focusCell('zed-1.txt');
  for (let i = 0; i < 3; i++) await key('Backspace');
  expect(searchBox().value).toBe('');
  expect(spreadGrid(), 'latched in Spread while focus stays in the grid').not.toBeNull();
  expect(detailsGrid()).toBeNull();
  expect(spreadGrid()!.contains(document.activeElement)).toBe(true);
  await key('z');
  expect(searchBox().value).toBe('z');
  expect(spreadGrid()).not.toBeNull();
  expect(spreadGrid()!.contains(document.activeElement)).toBe(true);
  await key('Escape');
  expect(searchBox().value).toBe('');
  expect(spreadGrid()).not.toBeNull();
});
it('the latch releases once the query is clear and focus leaves the grid', async () => {
  bigFolder();
  await open();
  await fireEvent.input(searchBox(), { target: { value: 'zed' } });
  await waitFor(() => expect(spreadGrid()).not.toBeNull());
  await focusCell('zed-1.txt');
  for (let i = 0; i < 3; i++) await key('Backspace');
  expect(spreadGrid()).not.toBeNull();
  await fireEvent.focusOut(document.activeElement!, { relatedTarget: searchBox() });
  searchBox().focus();
  await waitFor(() => expect(detailsGrid()).not.toBeNull());
});
it('the latch is dropped by the next folder load', async () => {
  bigFolder();
  await open();
  await fireEvent.input(searchBox(), { target: { value: 'zed' } });
  await waitFor(() => expect(spreadGrid()).not.toBeNull());
  await focusCell('zed-1.txt');
  for (let i = 0; i < 3; i++) await key('Backspace');
  setFolder(`${root}\\sub`, Array.from({ length: 200 }, (_, i) => [`s-${i}.txt`, 'file'] as [string, 'file']));
  const { emit } = await import('../support/stackSurfaceHarness');
  await emit('stack-popup:open', { path: `${root}\\sub`, requestId: 'next' });
  await waitFor(() => expect(pathBox().value).toBe(`${root}\\sub`));
  await waitFor(() => expect(detailsGrid()).not.toBeNull());
});

// 5 ------------------------------------------------------------------ rows independent of the horizontal scrollbar
it('rows per column does not change when the horizontal scrollbar shrinks clientHeight (offsetHeight constant)', async () => {
  geo.spreadClientH = 103; // 120px body minus a 17px horizontal scrollbar
  await openSpread();
  expect(spreadGrid()!.getAttribute('aria-rowcount')).toBe('4');
  expect(cells().map((c) => c.getAttribute('aria-rowindex'))).toEqual(['1', '2', '3', '4', '1', '2', '3', '4', '1', '2']);
});
it('rows per column is stable when overflow toggles the scrollbar on and off', async () => {
  await openSpread();
  expect(spreadGrid()!.getAttribute('aria-rowcount')).toBe('4');
  geo.spreadClientH = 103;
  window.dispatchEvent(new Event('resize'));
  await tick();
  expect(spreadGrid()!.getAttribute('aria-rowcount')).toBe('4');
  geo.spreadClientH = null;
  window.dispatchEvent(new Event('resize'));
  await tick();
  expect(spreadGrid()!.getAttribute('aria-rowcount')).toBe('4');
});

// 6 ------------------------------------------------------------------ first paint
it('first open in Auto with a measurable host never mounts the Details grid when the folder fits', async () => {
  mockGeometry();
  let detailsSeen = 0;
  const observer = new MutationObserver((mutations) => {
    for (const m of mutations) for (const n of m.addedNodes) if (n instanceof Element && (n.matches('[aria-label="Folder details"]') || n.querySelector('[aria-label="Folder details"]'))) detailsSeen++;
  });
  observer.observe(document.body, { childList: true, subtree: true });
  overrides.set('get_stack_popup_request', () => ({ path: root, requestId: 'first-paint' }));
  render(StackPopupSurface);
  await waitFor(() => expect(spreadGrid()).not.toBeNull());
  await tick();
  observer.disconnect();
  expect(detailsSeen, 'Details flashed before Spread').toBe(0);
});
