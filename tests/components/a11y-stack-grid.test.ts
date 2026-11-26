import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { baseOf, emit, overrides, resetHarness, root, setFolder } from '../support/stackSurfaceHarness';

vi.mock('@tauri-apps/api/core', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/event', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/window', async () => import('../support/stackSurfaceHarness'));

import StackPopupSurface from '../../src/components/StackPopupSurface.svelte';

// VIS-16 (Stack details header) + VIS-24 acceptance: valid grid > row > gridcell ownership with NO
// <button role="row">; selected rows are aria-selected; sortable header = columnheader wrapper (aria-sort)
// containing a real <button>. Keyboard, selection and activation keep working.
const docs = `${root}\\docs`;
beforeEach(() => {
  resetHarness();
  setFolder(root, [['docs', 'folder'], ['apple.txt', 'file'], ['banana.txt', 'file'], ['cherry.txt', 'file']]);
  setFolder(docs, [['inner.txt', 'file']]);
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} });
});
afterEach(() => vi.unstubAllGlobals());

const pathBox = () => screen.getByRole('textbox', { name: 'Current folder path' }) as HTMLInputElement;
const rows = () => [...document.querySelectorAll<HTMLElement>('[role="row"][data-stack-entry-path]')];
const names = () => rows().map((row) => baseOf(row.getAttribute('data-stack-entry-path')!));
const selected = () => screen.queryAllByRole('row', { selected: true }).map((row) => baseOf(row.getAttribute('data-stack-entry-path')!));
const key = (k: string, init: KeyboardEventInit = {}) => fireEvent.keyDown(window, { key: k, ...init });
async function open() {
  overrides.set('get_stack_popup_request', () => ({ path: root, requestId: 'a11y-open' }));
  const view = render(StackPopupSurface);
  await waitFor(() => expect(pathBox().value).toBe(root));
  await waitFor(() => expect(names().length).toBe(4));
  return view;
}

it('no element combines <button> with role="row"; entry rows are non-interactive-element rows', async () => {
  await open();
  expect(document.querySelectorAll('button[role="row"]')).toHaveLength(0);
  for (const row of rows()) {
    expect(row.tagName).not.toBe('BUTTON');
    expect(row.closest('button')).toBeNull();
  }
});

it('grid owns the header row and a rowgroup of rows; each entry row owns exactly four gridcells with colindex', async () => {
  await open();
  const grid = screen.getByRole('grid', { name: 'Folder details' });
  const headerRow = within(grid).getAllByRole('row')[0];
  expect(headerRow.parentElement === grid || headerRow.parentElement?.getAttribute('role') === 'rowgroup').toBe(true);
  expect([...headerRow.children].map((c) => c.getAttribute('role'))).toEqual(['columnheader', 'columnheader', 'columnheader', 'columnheader']);
  const group = rows()[0].parentElement!;
  expect(group.getAttribute('role')).toBe('rowgroup');
  expect(grid.contains(group)).toBe(true);
  for (const row of rows()) {
    expect(row.parentElement).toBe(group);
    const owned = [...row.children].map((child) => child.getAttribute('role'));
    expect(owned).toEqual(['gridcell', 'gridcell', 'gridcell', 'gridcell']);
    expect([...row.children].map((c) => c.getAttribute('aria-colindex'))).toEqual(['1', '2', '3', '4']);
    expect(row.getAttribute('aria-rowindex')).toMatch(/^\d+$/);
  }
});

it('selection is exposed on the row as aria-selected (true on the selected row, false on the rest)', async () => {
  await open();
  const order = names();
  await fireEvent.click(screen.getByText('banana.txt'));
  expect(selected()).toEqual(['banana.txt']);
  for (const row of rows()) expect(row.getAttribute('aria-selected')).toBe(baseOf(row.getAttribute('data-stack-entry-path')!) === 'banana.txt' ? 'true' : 'false');
  await key('ArrowDown');
  expect(selected()).toEqual([order[order.indexOf('banana.txt') + 1]]);
});

it('keyboard still navigates and activates: ArrowDown selects the first row, Enter opens the selected folder', async () => {
  await open();
  await key('ArrowDown');
  expect(selected()).toEqual([names()[0]]);
  await fireEvent.click(screen.getByText('docs'));
  await key('Enter');
  await waitFor(() => expect(pathBox().value).toBe(docs));
});

it('row pointer behaviour is intact: double-click opens a folder and a context-menu event on a row is handled', async () => {
  await open();
  const row = screen.getByText('docs').closest<HTMLElement>('[role="row"]')!;
  await fireEvent.contextMenu(row);
  expect(selected()).toContain('docs');
  await fireEvent.dblClick(row);
  await waitFor(() => expect(pathBox().value).toBe(docs));
  await emit('stack-popup:open', { path: root, requestId: 'noop' });
});

it('sortable headers: columnheader wrapper is not a button, carries aria-sort, and wraps one real button that sorts', async () => {
  await open();
  for (const name of [/Name/, /Type/, /Size/, /Modified/]) {
    const header = screen.getByRole('columnheader', { name });
    expect(header.tagName).not.toBe('BUTTON');
    expect(header.closest('button')).toBeNull();
    expect(['ascending', 'descending', 'none']).toContain(header.getAttribute('aria-sort'));
    const buttons = within(header).getAllByRole('button');
    expect(buttons).toHaveLength(1);
    expect(buttons[0].getAttribute('aria-sort')).toBeNull();
  }
  expect(screen.getByRole('columnheader', { name: /Name/ }).getAttribute('aria-sort')).toBe('ascending');
  const size = () => screen.getByRole('columnheader', { name: /Size/ });
  await fireEvent.click(within(size()).getByRole('button'));
  expect(size().getAttribute('aria-sort')).toBe('ascending');
  expect(screen.getByRole('columnheader', { name: /Name/ }).getAttribute('aria-sort')).toBe('none');
  await fireEvent.click(within(size()).getByRole('button'));
  expect(size().getAttribute('aria-sort')).toBe('descending');
});

// ---- Review follow-ups: single tab stop, retained-row guards, sort-header keys ----
import { argsOf, deferred, join } from '../support/stackSurfaceHarness';

const gridEl = () => screen.getByRole('grid', { name: 'Folder details' });
const focusedTarget = (): Element | null => {
  const grid = gridEl();
  const descendant = grid.getAttribute('aria-activedescendant');
  if (document.activeElement === grid && descendant) return document.getElementById(descendant);
  return document.activeElement;
};
const selectedRow = () => rows().find((row) => row.getAttribute('aria-selected') === 'true')!;
const tabStopsInBody = () => {
  const grid = gridEl();
  return (grid.tabIndex >= 0 ? 1 : 0) + rows().filter((row) => row.tabIndex >= 0 && row.getAttribute('aria-disabled') !== 'true').length;
};

it('the grid body exposes exactly one tab stop: roving row (grid tabindex=-1) or grid + aria-activedescendant', async () => {
  await open();
  await fireEvent.click(screen.getByText('banana.txt'));
  expect(tabStopsInBody(), 'grid and rows must not both be tab stops').toBe(1);
  const grid = gridEl();
  if (grid.tabIndex >= 0) {
    const target = document.getElementById(grid.getAttribute('aria-activedescendant') ?? '');
    expect(target, 'single-stop grid must point aria-activedescendant at the selected row').toBe(selectedRow());
  } else {
    expect(rows().filter((row) => row.tabIndex === 0)).toEqual([selectedRow()]);
  }
});

it('ArrowDown from inside the body moves focus (or aria-activedescendant) to the newly selected row', async () => {
  await open();
  const first = rows()[0];
  first.focus();
  await fireEvent.keyDown(first, { key: 'ArrowDown' });
  const afterFirst = selectedRow();
  expect(focusedTarget(), 'focus must follow the first selection').toBe(afterFirst);
  await fireEvent.keyDown(document.activeElement ?? first, { key: 'ArrowDown' });
  const afterSecond = selectedRow();
  expect(afterSecond).not.toBe(afterFirst);
  expect(focusedTarget(), 'focus must follow selection, not stay on the old row').toBe(afterSecond);
  expect(tabStopsInBody()).toBe(1);
});

it('type-to-select moves focus (or aria-activedescendant) to the matched row', async () => {
  await open();
  const first = rows()[0];
  first.focus();
  await fireEvent.keyDown(first, { key: 'c' });
  expect(baseOf(selectedRow().getAttribute('data-stack-entry-path')!)).toBe('cherry.txt');
  expect(focusedTarget()).toBe(selectedRow());
});

it('while rows are retained (aria-disabled during a slow folder load), Enter and F2 on the selected row do nothing', async () => {
  setFolder(root, [['docs', 'folder'], ['docs2', 'folder'], ['apple.txt', 'file']]);
  overrides.set('get_stack_popup_request', () => ({ path: root, requestId: 'a11y-retained' }));
  render(StackPopupSurface);
  await waitFor(() => expect(names().length).toBe(3));
  const slow = deferred<unknown>();
  overrides.set('read_stack_folder', (args) => (args.path === docs ? slow.promise : { path: args.path, offset: 0, limit: 1, total: 0, hasMore: false, warnings: [], items: [] }));
  await fireEvent.dblClick(screen.getByText('docs'));
  await waitFor(() => expect(rows().length > 0 && rows().every((row) => row.getAttribute('aria-disabled') === 'true')).toBe(true));
  const reads = argsOf('read_stack_folder').length;
  await key('Enter');
  await key('F2');
  await new Promise((resolve) => setTimeout(resolve, 30));
  expect(document.querySelector('.inline-editor'), 'F2 must not start a rename on retained rows').toBeNull();
  expect(argsOf('read_stack_folder').length, 'Enter must not activate a retained row (no new folder read)').toBe(reads);
  expect(pathBox().value).toBe(docs);
  slow.resolve({ path: docs, offset: 0, limit: 1, total: 0, hasMore: false, warnings: [], items: [] });
});

it('Enter and Space on a focused sort-header button are left to the button (not default-prevented) and never activate the selected entry', async () => {
  await open();
  await fireEvent.click(screen.getByText('docs'));
  const button = within(screen.getByRole('columnheader', { name: /Size/ })).getByRole('button');
  button.focus();
  const readsBefore = argsOf('read_stack_folder').length;
  const enterAllowed = await fireEvent.keyDown(button, { key: 'Enter' });
  const spaceAllowed = await fireEvent.keyDown(button, { key: ' ' });
  expect(enterAllowed, 'Enter on a header button must not be preventDefault-ed (native click would be cancelled)').toBe(true);
  expect(spaceAllowed).toBe(true);
  await new Promise((resolve) => setTimeout(resolve, 30));
  expect(pathBox().value).toBe(root);
  expect(argsOf('read_stack_folder').length).toBe(readsBefore);
  expect(selected()).toEqual(['docs']);
  void join;
});
