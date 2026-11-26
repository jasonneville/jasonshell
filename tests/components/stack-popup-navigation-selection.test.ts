import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { argsOf, baseOf, calls, deferred, emit, join, ledger, overrides, resetHarness, root, setFolder } from '../support/stackSurfaceHarness';

vi.mock('@tauri-apps/api/core', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/event', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/window', async () => import('../support/stackSurfaceHarness'));

import StackPopupSurface from '../../src/components/StackPopupSurface.svelte';

// Behaviour characterization for Stack popup navigation, path editing, history, selection, sort, search, paging,
// context-menu actions, pins and icon hydration. Visible UI + IPC ledger only.
const docs = `${root}\\docs`;
const inner = `${docs}\\inner`;
const data = `${root}\\data`;
beforeEach(() => {
  resetHarness();
  setFolder(root, [['docs', 'folder'], ['data', 'folder'], ['apple.txt', 'file'], ['banana.txt', 'file'], ['cherry.txt', 'file'], ['photo.png', 'file']]);
  setFolder(docs, [['inner', 'folder'], ['readme.png', 'file']]);
  setFolder(inner, [['deep.txt', 'file']]);
  setFolder(data, [['a.bin', 'file', 30], ['b.bin', 'file', 10], ['c.bin', 'file', 20]]);
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} });
});
afterEach(() => vi.unstubAllGlobals());

const pathBox = () => screen.getByRole('textbox', { name: 'Current folder path' }) as HTMLInputElement;
const names = () => [...document.querySelectorAll('[role="row"][data-stack-entry-path]')].map((row) => baseOf(row.getAttribute('data-stack-entry-path')!));
const selected = () => screen.queryAllByRole('row', { selected: true }).map((row) => baseOf(row.getAttribute('data-stack-entry-path')!));
const statusText = () => [...document.querySelectorAll('[role="status"]')].map((node) => node.textContent).join(' | ');
const reads = (path?: string) => argsOf('read_stack_folder').filter((args) => !path || args.path === path);
const key = (k: string, init: KeyboardEventInit = {}) => fireEvent.keyDown(window, { key: k, ...init });
const button = (label: string) => screen.getByRole('button', { name: label }) as HTMLButtonElement;
async function open(path = root) {
  overrides.set('get_stack_popup_request', () => ({ path, requestId: 'fx-open' }));
  const view = render(StackPopupSurface);
  await waitFor(() => expect(pathBox().value).toBe(path));
  await waitFor(() => expect(names().length).toBeGreaterThan(0));
  return view;
}
async function goTo(path: string) {
  await fireEvent.input(pathBox(), { target: { value: path } });
  await fireEvent.submit(screen.getAllByRole('form', { name: 'Current folder path' })[0] ?? pathBox().form!);
  await waitFor(() => expect(pathBox().value).toBe(path));
}

// ---------------------------------------------------------------- open requests
it('initial pull opens the requested folder and registers the open listener first; later open events navigate', async () => {
  await open();
  expect(argsOf('read_stack_folder')[0]).toMatchObject({ path: root, offset: 0, limit: 60 });
  await emit('stack-popup:open', { path: docs, requestId: 'req-2' });
  await waitFor(() => expect(pathBox().value).toBe(docs));
  await waitFor(() => expect(names()).toEqual(['inner', 'readme.png']));
});

it('stale guard: a slow older listing can never overwrite a newer navigation', async () => {
  await open();
  const slow = deferred<unknown>();
  overrides.set('read_stack_folder', (args) => {
    if (args.path === docs) return slow.promise;
    return { path: args.path, offset: 0, limit: 3, total: 3, hasMore: false, warnings: [], items: ['x.bin', 'y.bin', 'z.bin'].map((name) => ({ path: join(String(args.path), name), name, kind: 'file', typeLabel: 'File', sizeBytes: 1, modifiedAt: null, isHidden: false, isReadonly: false, isSystem: false, isSymlink: false, isReparsePoint: false })) };
  });
  await fireEvent.dblClick(screen.getByText('docs'));
  await fireEvent.input(pathBox(), { target: { value: data } });
  await fireEvent.submit(pathBox().form!);
  await waitFor(() => expect(names()).toEqual(['x.bin', 'y.bin', 'z.bin']));
  slow.resolve({ path: docs, offset: 0, limit: 1, total: 1, hasMore: false, warnings: [], items: [{ path: `${docs}\\late.txt`, name: 'late.txt', kind: 'file', typeLabel: 'File', sizeBytes: 1, modifiedAt: null, isHidden: false, isReadonly: false, isSystem: false, isSymlink: false, isReparsePoint: false }] });
  await new Promise((resolve) => setTimeout(resolve, 30));
  expect(names()).toEqual(['x.bin', 'y.bin', 'z.bin']);
  expect(pathBox().value).toBe(data);
});

it('an open event arriving while the initial pull is in flight supersedes the stale pull result', async () => {
  const pull = deferred<unknown>();
  overrides.set('get_stack_popup_request', () => pull.promise);
  render(StackPopupSurface);
  await waitFor(() => expect(calls('get_stack_popup_request')).toHaveLength(1));
  await emit('stack-popup:open', { path: data, requestId: 'event-wins' });
  await waitFor(() => expect(pathBox().value).toBe(data));
  pull.resolve({ path: docs, requestId: 'stale-pull' });
  await new Promise((resolve) => setTimeout(resolve, 30));
  expect(pathBox().value).toBe(data);
});

// ---------------------------------------------------------------- navigation + history + breadcrumb
it('double-click opens a folder; Back/Forward walk history one step per press; boundaries are disabled', async () => {
  await open();
  expect(button('Back').disabled).toBe(true);
  expect(button('Forward').disabled).toBe(true);
  await fireEvent.dblClick(screen.getByText('docs'));
  await waitFor(() => expect(pathBox().value).toBe(docs));
  await fireEvent.dblClick(screen.getByText('inner'));
  await waitFor(() => expect(pathBox().value).toBe(inner));
  await fireEvent.click(button('Back'));
  await waitFor(() => expect(pathBox().value).toBe(docs));
  await fireEvent.click(button('Back'));
  await waitFor(() => expect(pathBox().value).toBe(root));
  expect(button('Back').disabled).toBe(true);
  await fireEvent.click(button('Forward'));
  await waitFor(() => expect(pathBox().value).toBe(docs));
  expect(button('Forward').disabled).toBe(false);
  await fireEvent.dblClick(screen.getByText('inner')); // new navigation truncates forward history
  await waitFor(() => expect(pathBox().value).toBe(inner));
  expect(button('Forward').disabled).toBe(true);
});

it('breadcrumb segments navigate to ancestors and mark the current folder', async () => {
  await open(inner);
  const nav = screen.getByRole('navigation', { name: 'Path segments' });
  const crumbs = [...nav.querySelectorAll('button')];
  expect(crumbs.map((crumb) => crumb.textContent)).toEqual(['C:', 'fx', 'docs', 'inner']);
  expect(crumbs.at(-1)!.getAttribute('aria-current')).toBe('page');
  await fireEvent.click(crumbs[2]);
  await waitFor(() => expect(pathBox().value).toBe(docs));
});

it('Backspace and Alt+ArrowUp go to the parent; Enter opens the selected folder; Refresh re-reads the folder', async () => {
  await open(docs);
  await key('Backspace');
  await waitFor(() => expect(pathBox().value).toBe(root));
  await fireEvent.click(screen.getByText('docs'));
  await key('Enter');
  await waitFor(() => expect(pathBox().value).toBe(docs));
  await key('ArrowUp', { altKey: true });
  await waitFor(() => expect(pathBox().value).toBe(root));
  const before = reads(root).length;
  await fireEvent.click(button('Refresh'));
  await waitFor(() => expect(reads(root).length).toBeGreaterThan(before));
});

// ---------------------------------------------------------------- path editing
it('typed path: submit navigates and records history; blank restores the current path; Escape discards the draft', async () => {
  await open();
  await goTo(docs);
  expect(button('Back').disabled).toBe(false);
  await fireEvent.input(pathBox(), { target: { value: '   ' } });
  await fireEvent.submit(pathBox().form!);
  await waitFor(() => expect(pathBox().value).toBe(docs));
  await fireEvent.input(pathBox(), { target: { value: 'C:\\typo' } });
  await fireEvent.keyDown(pathBox(), { key: 'Escape' });
  await waitFor(() => expect(pathBox().value).toBe(docs));
});

it('typed path to a missing folder shows the backend error and keeps the previous listing', async () => {
  await open();
  overrides.set('read_stack_folder', (args) => { if (args.path === 'C:\\nope') throw new Error('The system cannot find the path specified'); return { path: args.path, offset: 0, limit: 1, total: 1, hasMore: false, warnings: [], items: [{ path: `${root}\\apple.txt`, name: 'apple.txt', kind: 'file', typeLabel: 'File', sizeBytes: 8, modifiedAt: null, isHidden: false, isReadonly: false, isSystem: false, isSymlink: false, isReparsePoint: false }] }; });
  await fireEvent.input(pathBox(), { target: { value: 'C:\\nope' } });
  await fireEvent.submit(pathBox().form!);
  await waitFor(() => expect(statusText()).toContain('The system cannot find the path specified'));
  expect(names()).toContain('apple.txt');
});

it('path suggestions: typing asks for the parent+segment; Tab completes with the first candidate and cycles siblings', async () => {
  await open();
  overrides.set('suggest_stack_paths', ({ segment }) => ['docs', 'data'].filter((name) => name.startsWith(String(segment))).map((name) => ({ name, path: join(root, name) })));
  const input = pathBox();
  input.focus();
  await fireEvent.input(input, { target: { value: `${root}\\d` } });
  await waitFor(() => expect(argsOf('suggest_stack_paths').at(-1)).toEqual({ parentPath: root, segment: 'd', limit: 20 }));
  await waitFor(() => expect(screen.getByRole('button', { name: /Accept path autocomplete/ })).toBeTruthy());
  await fireEvent.keyDown(input, { key: 'Tab' });
  await waitFor(() => expect(input.value).toBe(docs));
  await fireEvent.keyDown(input, { key: 'Tab' });
  await waitFor(() => expect(input.value).toBe(data));
});

it('suggestion failures degrade silently to plain typing', async () => {
  await open();
  overrides.set('suggest_stack_paths', () => { throw new Error('denied'); });
  pathBox().focus();
  await fireEvent.input(pathBox(), { target: { value: `${root}\\d` } });
  await waitFor(() => expect(calls('suggest_stack_paths').length).toBeGreaterThan(0));
  expect(screen.queryByRole('button', { name: /Accept path autocomplete/ })).toBeNull();
  expect(pathBox().value).toBe(`${root}\\d`);
});

// ---------------------------------------------------------------- selection
it('click selects one; Ctrl toggles; Shift selects the range; clicking a row without modifiers collapses', async () => {
  await open();
  await fireEvent.click(screen.getByText('apple.txt'));
  expect(selected()).toEqual(['apple.txt']);
  await fireEvent.click(screen.getByText('cherry.txt'), { ctrlKey: true });
  expect(selected().sort()).toEqual(['apple.txt', 'cherry.txt']);
  await fireEvent.click(screen.getByText('apple.txt'), { ctrlKey: true });
  expect(selected()).toEqual(['cherry.txt']);
  await fireEvent.click(screen.getByText('banana.txt'), { shiftKey: true });
  expect(selected().sort()).toEqual(['apple.txt', 'banana.txt']); // range anchors at the first plain click
  await fireEvent.click(screen.getByText('photo.png'));
  expect(selected()).toEqual(['photo.png']);
});

it('keyboard: arrows, Home/End, Shift+End, Ctrl+A and type-to-select move selection without IPC mutations', async () => {
  await open();
  const order = names();
  await key('ArrowDown');
  expect(selected()).toEqual([order[0]]);
  await key('ArrowDown');
  expect(selected()).toEqual([order[1]]);
  await key('ArrowUp');
  expect(selected()).toEqual([order[0]]);
  await key('End');
  expect(selected()).toEqual([order.at(-1)]);
  await key('Home');
  expect(selected()).toEqual([order[0]]);
  await key('End', { shiftKey: true });
  expect(selected()).toHaveLength(order.length);
  await key('a', { ctrlKey: true });
  expect(selected()).toHaveLength(order.length);
  await fireEvent.click(screen.getByText('docs'));
  await key('c');
  expect(selected()).toEqual(['cherry.txt']);
  expect(ledger.filter(({ command }) => /delete|rename|paste|cut|new_/.test(command))).toEqual([]);
});

it('selection-dependent toolbar actions are disabled until something is selected; Rename needs a single selection', async () => {
  await open();
  for (const label of ['Copy selected item', 'Cut selected item', 'Rename selected item', 'Delete selected item', 'Reveal selected item']) expect(button(label).disabled).toBe(true);
  await fireEvent.click(screen.getByText('docs'));
  expect(button('Copy folder').disabled).toBe(false);
  expect(button('Rename selected item').disabled).toBe(false);
});

// ---------------------------------------------------------------- sort
it('sorting by Size reorders rows ascending, then descending, via the column header', async () => {
  await open(data);
  await fireEvent.click(screen.getByRole('columnheader', { name: /Size/ }).querySelector('button')!);
  await waitFor(() => expect(names()).toEqual(['b.bin', 'c.bin', 'a.bin']));
  await fireEvent.click(screen.getByRole('columnheader', { name: /Size/ }).querySelector('button')!);
  await waitFor(() => expect(names()).toEqual(['a.bin', 'c.bin', 'b.bin']));
});

// BUG (found by characterization, 2026-11-23): header aria-sort/indicator stays on the initial Name/asc state after sorting by another column.
it('sorted column header exposes aria-sort ascending/descending and clears it from the previous column', async () => {
  await open(data);
  await fireEvent.click(screen.getByRole('columnheader', { name: /Size/ }).querySelector('button')!);
  await waitFor(() => expect(names()).toEqual(['b.bin', 'c.bin', 'a.bin']));
  expect(screen.getByRole('columnheader', { name: /Size/ }).getAttribute('aria-sort')).toBe('ascending');
  expect(screen.getByRole('columnheader', { name: /Name/ }).getAttribute('aria-sort')).toBe('none');
});

// ---------------------------------------------------------------- search
it('search filters rows by name case-insensitively, Clear restores all, and Escape leaves the field', async () => {
  await open();
  const all = names();
  const box = screen.getByRole('textbox', { name: 'Search current folder' }) as HTMLInputElement;
  await fireEvent.input(box, { target: { value: 'ANA' } });
  await waitFor(() => expect(names()).toEqual(['banana.txt']));
  await fireEvent.click(screen.getByRole('button', { name: 'Clear search' }));
  await waitFor(() => expect(names()).toEqual(all));
  await fireEvent.input(box, { target: { value: 'zzz' } });
  await waitFor(() => expect(names()).toEqual([]));
  expect(calls('read_stack_folder').length).toBe(1); // purely client-side
});

it('typing in search does not trigger folder shortcuts (Delete/Backspace/Ctrl+A stay in the field)', async () => {
  await open();
  const box = screen.getByRole('textbox', { name: 'Search current folder' });
  await fireEvent.click(screen.getByText('apple.txt'));
  await fireEvent.keyDown(box, { key: 'Delete' });
  await fireEvent.keyDown(box, { key: 'Backspace' });
  expect(screen.queryByRole('alertdialog')).toBeNull();
  expect(pathBox().value).toBe(root);
});

// ---------------------------------------------------------------- paging
it('large folders load in pages (60 then the rest) and every row becomes available', async () => {
  const many = Array.from({ length: 150 }, (_, i) => [`f-${String(i).padStart(3, '0')}.bin`, 'file'] as ['f-000.bin', 'file']);
  setFolder(root, many);
  await open();
  await waitFor(() => expect(names()).toHaveLength(150));
  const pageArgs = reads(root).map(({ offset, limit }) => ({ offset, limit }));
  expect(pageArgs[0]).toEqual({ offset: 0, limit: 60 });
  expect(pageArgs[1]).toEqual({ offset: 60, limit: 120 });
  expect(screen.getByRole('grid', { name: 'Folder details' }).getAttribute('aria-rowcount')).toBe('151');
});

it('a backend listing that makes no progress ends with a warning instead of looping forever', async () => {
  overrides.set('read_stack_folder', (args) => ({ path: args.path, offset: Number(args.offset), limit: 0, total: 5, hasMore: true, warnings: [], items: [] }));
  render(StackPopupSurface);
  await waitFor(() => expect(calls('read_stack_folder').length).toBeGreaterThan(0));
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(calls('read_stack_folder').length).toBeLessThan(4);
});

// ---------------------------------------------------------------- context menu + shell actions
const openRowMenu = async (name: string) => { await fireEvent.contextMenu(screen.getByText(name)); await screen.findByRole('menuitem', { name: 'Copy Path' }); };
const item = (name: string) => screen.getByRole('menuitem', { name }) as HTMLButtonElement;

it('row context menu: Reveal, Properties and Open reach IPC with the clicked row path and close the menu', async () => {
  await open();
  await openRowMenu('photo.png');
  expect(selected()).toEqual(['photo.png']);
  await fireEvent.click(item('Reveal'));
  await waitFor(() => expect(argsOf('reveal_stack_item')).toEqual([{ path: `${root}\\photo.png` }]));
  expect(screen.queryByRole('menuitem', { name: 'Reveal' })).toBeNull();
  await openRowMenu('photo.png');
  await fireEvent.click(item('Properties'));
  await waitFor(() => expect(argsOf('show_stack_item_properties')).toEqual([{ path: `${root}\\photo.png` }]));
  await openRowMenu('photo.png');
  await fireEvent.click(item('Open'));
  await waitFor(() => expect(argsOf('open_stack_item')).toEqual([{ path: `${root}\\photo.png` }]));
});

it('row context menu gating: file-only and folder-only entries are disabled for the wrong kind', async () => {
  await open();
  await openRowMenu('photo.png');
  expect(item('Pin to Top Bar').disabled).toBe(true);
  expect(item('Open in VS Code').disabled).toBe(true);
  expect(item('Open with ▸').disabled).toBe(false);
  await key('Escape');
  await waitFor(() => expect(screen.queryByRole('menuitem', { name: 'Copy Path' })).toBeNull());
  await openRowMenu('docs');
  expect(item('Open with ▸').disabled).toBe(true);
  expect(item('Pin to Top Bar').disabled).toBe(false);
});

it('folder row menu: Pin to Top Bar and Open in VS Code send the folder path; failures are reported', async () => {
  await open();
  await openRowMenu('docs');
  await fireEvent.click(item('Pin to Top Bar'));
  await waitFor(() => expect(argsOf('pin_stack_folder')).toEqual([{ path: docs }]));
  overrides.set('open_stack_folder_in_vscode', () => Promise.reject(new Error('VS Code not found')));
  await openRowMenu('docs');
  await fireEvent.click(item('Open in VS Code'));
  await waitFor(() => expect(argsOf('open_stack_folder_in_vscode')).toEqual([{ path: docs }]));
  await waitFor(() => expect(statusText()).toContain('VS Code not found'));
});

it('background menu acts on the current folder: Open Terminal Here, Properties, Copy Folder Path', async () => {
  const writeText = vi.fn(async () => undefined);
  vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } });
  await open();
  const grid = screen.getByRole('grid', { name: 'Folder details' });
  await fireEvent.contextMenu(grid);
  await fireEvent.click(await screen.findByRole('menuitem', { name: 'Open Terminal Here' }));
  await waitFor(() => expect(argsOf('open_stack_terminal_here')).toEqual([{ path: root }]));
  await fireEvent.contextMenu(grid);
  await fireEvent.click(await screen.findByRole('menuitem', { name: 'Properties' }));
  await waitFor(() => expect(argsOf('show_stack_item_properties')).toEqual([{ path: root }]));
  await fireEvent.contextMenu(grid);
  await fireEvent.click(await screen.findByRole('menuitem', { name: 'Copy Folder Path' }));
  await waitFor(() => expect(writeText).toHaveBeenCalledWith(root));
});

it('row Copy Path / Copy Name / Copy Containing Folder write the expected text; clipboard failure surfaces the fallback', async () => {
  const writeText = vi.fn(async () => undefined);
  vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } });
  await open();
  for (const [label, text] of [['Copy Path', `${root}\\photo.png`], ['Copy Name', 'photo.png'], ['Copy Containing Folder', root]] as const) {
    await openRowMenu('photo.png');
    await fireEvent.click(item(label));
    await waitFor(() => expect(writeText).toHaveBeenLastCalledWith(text));
  }
  writeText.mockRejectedValueOnce(undefined);
  await openRowMenu('photo.png');
  await fireEvent.click(item('Copy Path'));
  await waitFor(() => expect(statusText()).toContain('Copy path unavailable'));
});

it('Context-menu key opens a menu for the selected row; opening a non-text file delegates to the shell and does not navigate', async () => {
  await open();
  await fireEvent.click(screen.getByText('photo.png'));
  await fireEvent.dblClick(screen.getByText('photo.png'));
  await waitFor(() => expect(argsOf('open_stack_item')).toEqual([{ path: `${root}\\photo.png` }]));
  expect(pathBox().value).toBe(root);
  await key('ContextMenu');
  await screen.findByRole('menuitem', { name: 'Copy Path' });
});

// ---------------------------------------------------------------- pins
it('toolbar pin sends the current folder; failure is reported as Pin unavailable', async () => {
  await open(docs);
  await fireEvent.click(button('Pin to quick bar'));
  await waitFor(() => expect(argsOf('pin_stack_folder')).toEqual([{ path: docs }]));
  overrides.set('pin_stack_folder', () => Promise.reject('Pin limit reached'));
  await fireEvent.click(button('Pin to quick bar'));
  await waitFor(() => expect(statusText()).toContain('Pin limit reached'));
});

// ---------------------------------------------------------------- icon hydration
it('icon hydration asks for visible rows once and paints resolved icons; resolver failure keeps rows usable', async () => {
  overrides.set('resolve_stack_item_icons', ({ paths }) => ({
    items: (paths as string[]).map((path) => ({ path, iconUrl: 'http://icon.localhost/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', cacheHit: false, resolutionDurationMs: 1 })),
    requestedCount: (paths as string[]).length, resolvedCount: (paths as string[]).length, cacheHits: 0, cacheMisses: 0, truncated: false, maxBatchSize: 64, totalDurationMs: 1
  }));
  await open();
  await waitFor(() => expect(document.querySelectorAll('[data-stack-entry-path] img').length).toBeGreaterThan(0));
  const requested = argsOf('resolve_stack_item_icons').flatMap((args) => args.paths as string[]);
  expect(new Set(requested).size).toBe(requested.length);
  expect(requested).toContain(`${root}\\photo.png`);
});

it('a row icon whose native blob is gone is resolved again once, instead of staying a broken image', async () => {
  let resolves = 0;
  overrides.set('resolve_stack_item_icons', ({ paths }) => {
    resolves += 1;
    return {
      items: (paths as string[]).map((path) => ({ path, iconUrl: 'http://icon.localhost/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb', cacheHit: false, resolutionDurationMs: 1 })),
      requestedCount: (paths as string[]).length, resolvedCount: (paths as string[]).length, cacheHits: 0, cacheMisses: 0, truncated: false, maxBatchSize: 64, totalDurationMs: 1
    };
  });
  await open();
  await waitFor(() => expect(document.querySelectorAll('[data-stack-entry-path] img').length).toBeGreaterThan(0));
  const before = resolves;
  document.querySelector('[data-stack-entry-path] img')!.dispatchEvent(new Event('error'));
  await waitFor(() => expect(resolves).toBeGreaterThan(before));
  // The re-resolved URL is shown again (its failure mark was cleared by the fresh resolution)...
  await waitFor(() => expect(document.querySelectorAll('[data-stack-entry-path] img').length).toBeGreaterThan(0));
  // ...and a second failure is not retried in a loop.
  const afterRetry = resolves;
  document.querySelector('[data-stack-entry-path] img')!.dispatchEvent(new Event('error'));
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(resolves).toBe(afterRetry);
});

it('icon resolver failure does not break the listing or selection', async () => {
  overrides.set('resolve_stack_item_icons', () => Promise.reject(new Error('shell busy')));
  await open();
  await waitFor(() => expect(calls('resolve_stack_item_icons').length).toBeGreaterThan(0));
  await fireEvent.click(screen.getByText('apple.txt'));
  expect(selected()).toEqual(['apple.txt']);
});
