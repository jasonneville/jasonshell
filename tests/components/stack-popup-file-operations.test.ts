import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { argsOf, baseOf, calls, deferred, emit, fs, ledger, nativeDrop, overrides, resetHarness, root, setFolder, windowState } from '../support/stackSurfaceHarness';

vi.mock('@tauri-apps/api/core', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/event', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/window', async () => import('../support/stackSurfaceHarness'));

import StackPopupSurface from '../../src/components/StackPopupSurface.svelte';

// Behaviour characterization for Stack popup file mutations: rename, new folder/file, delete confirm + undo,
// clipboard copy/cut/paste, progress events, native/HTML drop. Assertions are visible UI + IPC ledger only.
const sub = `${root}\\sub`;
const alpha = `${root}\\alpha.txt`;
const beta = `${root}\\beta.txt`;
beforeEach(() => {
  resetHarness();
  setFolder(root, [['sub', 'folder'], ['alpha.txt', 'file'], ['beta.txt', 'file'], ['gamma.log', 'file']]);
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} });
});
afterEach(() => vi.unstubAllGlobals());

async function open() {
  const view = render(StackPopupSurface);
  await screen.findByText('alpha.txt');
  await waitFor(() => expect((screen.getByRole('textbox', { name: 'Current folder path' }) as HTMLInputElement).value).toBe(root));
  return view;
}
const rowOf = (name: string) => screen.getByText(name).closest('[role="row"]') as HTMLElement;
const selected = () => screen.queryAllByRole('row', { selected: true }).map((row) => row.getAttribute('data-stack-entry-path'));
const click = (label: string) => fireEvent.click(screen.getByRole('button', { name: label }));
const status = () => screen.getByRole('status', { name: '' }).textContent ?? '';
const statusText = () => [...document.querySelectorAll('[role="status"]')].map((node) => node.textContent).join(' | ');
const names = () => [...document.querySelectorAll('[role="row"][data-stack-entry-path]')].map((row) => baseOf(row.getAttribute('data-stack-entry-path')!));
const order = (...commands: string[]) => ledger.map((entry) => entry.command).filter((command) => commands.includes(command));
async function pick(name: string) { await fireEvent.click(screen.getByText(name)); await waitFor(() => expect(rowOf(name).getAttribute('aria-selected')).toBe('true')); }

// ---------------------------------------------------------------- new folder
it('New folder: inline editor defaults to "New Folder", submit creates it in the current folder and selects it', async () => {
  await open();
  click('New folder');
  const input = await screen.findByLabelText('New folder name') as HTMLInputElement;
  expect(input.value).toBe('New Folder');
  await fireEvent.input(input, { target: { value: 'Photos' } });
  await fireEvent.click(screen.getByRole('button', { name: 'OK' }));
  await waitFor(() => expect(argsOf('new_stack_folder')).toEqual([{ parent: root, name: 'Photos' }]));
  await waitFor(() => expect(names()).toContain('Photos'));
  expect(selected()).toEqual([`${root}\\Photos`]);
  expect(screen.queryByLabelText('New folder name')).toBeNull();
});

it('New folder: blank name never reaches IPC; backend failure keeps the draft and shows the reason', async () => {
  await open();
  click('New folder');
  const input = await screen.findByLabelText('New folder name');
  await fireEvent.input(input, { target: { value: '   ' } });
  await fireEvent.click(screen.getByRole('button', { name: 'OK' }));
  expect(calls('new_stack_folder')).toHaveLength(0);
  overrides.set('new_stack_folder', () => { throw 'A folder with that name already exists'; });
  await fireEvent.input(input, { target: { value: 'sub' } });
  await fireEvent.click(screen.getByRole('button', { name: 'OK' }));
  await waitFor(() => expect(statusText()).toContain('A folder with that name already exists'));
  expect((screen.getByLabelText('New folder name') as HTMLInputElement).value).toBe('sub');
});

it('Ctrl+Shift+N opens new-folder editor; Escape cancels it without IPC', async () => {
  await open();
  await fireEvent.keyDown(window, { key: 'N', ctrlKey: true, shiftKey: true });
  await screen.findByLabelText('New folder name');
  await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(screen.queryByLabelText('New folder name')).toBeNull();
  expect(calls('new_stack_folder')).toHaveLength(0);
});

// ---------------------------------------------------------------- new text file
it('background context menu New Text File creates a file and opens its name for inline rename', async () => {
  await open();
  await fireEvent.contextMenu(screen.getByRole('grid', { name: 'Folder details' }));
  await fireEvent.click(await screen.findByRole('menuitem', { name: 'New Text File' }));
  await waitFor(() => expect(argsOf('new_stack_text_file')).toEqual([{ parent: root }]));
  const rename = await screen.findByLabelText('Rename item') as HTMLInputElement;
  expect(rename.value).toBe('New Text Document.txt');
  expect(selected()).toEqual([`${root}\\New Text Document.txt`]);
});

// ---------------------------------------------------------------- rename
it('Rename: toolbar button edits the selected name; submit renames via IPC, refreshes and selects the new path', async () => {
  await open();
  await pick('alpha.txt');
  click('Rename selected item');
  const input = await screen.findByLabelText('Rename item') as HTMLInputElement;
  expect(input.value).toBe('alpha.txt');
  await fireEvent.input(input, { target: { value: 'omega.txt' } });
  await fireEvent.click(screen.getByRole('button', { name: 'OK' }));
  await waitFor(() => expect(argsOf('rename_stack_item')).toEqual([{ path: alpha, newName: 'omega.txt' }]));
  await waitFor(() => expect(names()).toContain('omega.txt'));
  expect(names()).not.toContain('alpha.txt');
  expect(selected()).toEqual([`${root}\\omega.txt`]);
});

it('Rename: unchanged or blank name issues no IPC; F2 starts rename and Escape cancels', async () => {
  await open();
  await pick('beta.txt');
  await fireEvent.keyDown(window, { key: 'F2' });
  const input = await screen.findByLabelText('Rename item');
  await fireEvent.click(screen.getByRole('button', { name: 'OK' }));
  await fireEvent.input(input, { target: { value: '  ' } });
  await fireEvent.click(screen.getByRole('button', { name: 'OK' }));
  expect(calls('rename_stack_item')).toHaveLength(0);
  await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(screen.queryByLabelText('Rename item')).toBeNull();
});

it('Rename failure surfaces backend message and keeps the old name listed', async () => {
  await open();
  await pick('gamma.log');
  overrides.set('rename_stack_item', () => Promise.reject(new Error('Access is denied')));
  click('Rename selected item');
  await fireEvent.input(await screen.findByLabelText('Rename item'), { target: { value: 'delta.log' } });
  await fireEvent.click(screen.getByRole('button', { name: 'OK' }));
  await waitFor(() => expect(statusText()).toContain('Access is denied'));
  expect(names()).toContain('gamma.log');
});

// ---------------------------------------------------------------- delete + undo
it('Delete: confirmation gates the IPC; Cancel keeps rows; confirm holds focus-loss, deletes with one operation id, releases hold, refreshes', async () => {
  await open();
  await pick('alpha.txt');
  click('Delete selected item');
  const dialog = await screen.findByRole('alertdialog');
  expect(dialog.textContent).toContain('Delete alpha.txt?');
  await fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
  expect(calls('delete_stack_items')).toHaveLength(0);
  expect(names()).toContain('alpha.txt');

  click('Delete selected item');
  await fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete' }));
  await waitFor(() => expect(names()).not.toContain('alpha.txt'));
  const [deleteArgs] = argsOf('delete_stack_items');
  expect(deleteArgs.paths).toEqual([alpha]);
  expect(typeof deleteArgs.operationId).toBe('string');
  expect(order('begin_stack_popup_focus_loss_hold', 'delete_stack_items', 'end_stack_popup_focus_loss_hold'))
    .toEqual(['begin_stack_popup_focus_loss_hold', 'delete_stack_items', 'end_stack_popup_focus_loss_hold']);
  expect(screen.queryByRole('alertdialog')).toBeNull();
});

it('Delete key and multi-selection: one batch call carries every selected path; Escape closes the prompt', async () => {
  await open();
  await pick('alpha.txt');
  await fireEvent.click(screen.getByText('beta.txt'), { ctrlKey: true });
  expect(selected()).toEqual([alpha, beta]);
  await fireEvent.keyDown(window, { key: 'Delete' });
  expect((await screen.findByRole('alertdialog')).textContent).toContain('Delete 2 items?');
  await fireEvent.keyDown(window, { key: 'Escape' });
  await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
  expect(calls('delete_stack_items')).toHaveLength(0);
  await fireEvent.keyDown(window, { key: 'Delete' });
  await fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete' }));
  await waitFor(() => expect(argsOf('delete_stack_items')).toHaveLength(1));
  expect(argsOf('delete_stack_items')[0].paths).toEqual([alpha, beta]);
});

it('Delete partial failure reports count and first reason; backend rejection reports Delete failure and still releases the focus hold', async () => {
  await open();
  await pick('alpha.txt');
  overrides.set('delete_stack_items', () => ({ deleted: 0, failures: [{ path: alpha, message: 'in use' }], undoMoveId: null }));
  await fireEvent.keyDown(window, { key: 'Delete' });
  await fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete' }));
  await waitFor(() => expect(statusText()).toContain('Delete completed with 1 failure: in use'));
  expect(names()).toContain('alpha.txt');
  await waitFor(() => expect((screen.getByRole('button', { name: 'Delete selected item' }) as HTMLButtonElement).disabled).toBe(false));

  overrides.set('delete_stack_items', () => Promise.reject(new Error('Recycle failed')));
  await fireEvent.keyDown(window, { key: 'Delete' });
  await fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete' }));
  await waitFor(() => expect(statusText()).toContain('Recycle failed'));
  expect(calls('end_stack_popup_focus_loss_hold')).toHaveLength(2);
});

it('Undo delete: button and Ctrl+Z restore through the receipt exactly once, then refresh rows', async () => {
  await open();
  await pick('alpha.txt');
  expect((screen.getByRole('button', { name: 'Undo move' }) as HTMLButtonElement).disabled).toBe(true);
  await fireEvent.keyDown(window, { key: 'Delete' });
  await fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete' }));
  const undo = await screen.findByRole('button', { name: 'Undo delete' });
  await waitFor(() => expect((undo as HTMLButtonElement).disabled).toBe(false));
  fs.get(root)!.push({ name: 'alpha.txt', kind: 'file' }); // what the native restore does
  await fireEvent.keyDown(window, { key: 'z', ctrlKey: true });
  await waitFor(() => expect(argsOf('undo_stack_move')).toEqual([{ undoMoveId: 'undo-1' }]));
  await waitFor(() => expect(names()).toContain('alpha.txt'));
  await waitFor(() => expect(statusText()).toContain('Deleted items restored'));
  await fireEvent.keyDown(window, { key: 'z', ctrlKey: true });
  expect(calls('undo_stack_move')).toHaveLength(1);
});

it('Ctrl+Z inside an editable field is not hijacked as folder undo', async () => {
  await open();
  await pick('alpha.txt');
  await fireEvent.keyDown(window, { key: 'Delete' });
  await fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete' }));
  await screen.findByRole('button', { name: 'Undo delete' });
  await waitFor(() => expect((screen.getByRole('button', { name: 'Undo delete' }) as HTMLButtonElement).disabled).toBe(false));
  await fireEvent.keyDown(screen.getByLabelText('Search current folder'), { key: 'z', ctrlKey: true });
  expect(calls('undo_stack_move')).toHaveLength(0);
});

// ---------------------------------------------------------------- clipboard + paste
it('Copy and Cut report item counts and send selected paths; both are disabled without a selection', async () => {
  await open();
  expect((screen.getByRole('button', { name: 'Cut selected item' }) as HTMLButtonElement).disabled).toBe(true);
  await pick('alpha.txt');
  click('Copy selected item');
  await waitFor(() => expect(argsOf('copy_stack_items')).toEqual([{ paths: [alpha] }]));
  await waitFor(() => expect(statusText()).toContain('Copied 1 item'));
  await fireEvent.click(screen.getByText('beta.txt'), { shiftKey: true });
  click('Cut selected item');
  await waitFor(() => expect(argsOf('cut_stack_items')).toEqual([{ paths: [alpha, beta] }]));
  await waitFor(() => expect(statusText()).toContain('Cut 2 items'));
});

it('Ctrl+C then Ctrl+V pastes a copy into the current folder with an operation id and refreshes the list', async () => {
  await open();
  await pick('alpha.txt');
  await fireEvent.keyDown(window, { key: 'c', ctrlKey: true });
  await waitFor(() => expect(calls('copy_stack_items')).toHaveLength(1));
  await fireEvent.keyDown(window, { key: 'v', ctrlKey: true });
  await waitFor(() => expect(names()).toContain('alpha.txt - Copy'));
  const [paste] = argsOf('paste_stack_items');
  expect(paste.destination).toBe(root);
  expect(typeof paste.operationId).toBe('string');
  expect(order('copy_stack_items', 'paste_stack_items')).toEqual(['copy_stack_items', 'paste_stack_items']);
});

it('Cut + paste into current folder moves rows, enables "Undo move", and Undo restores via the receipt', async () => {
  await open();
  await pick('gamma.log');
  await fireEvent.keyDown(window, { key: 'x', ctrlKey: true });
  await waitFor(() => expect(calls('cut_stack_items')).toHaveLength(1));
  await fireEvent.click(screen.getByText('sub'), { detail: 1 });
  await fireEvent.dblClick(screen.getByText('sub'));
  await waitFor(() => expect((screen.getByRole('textbox', { name: 'Current folder path' }) as HTMLInputElement).value).toBe(sub));
  click('Paste into current folder');
  await waitFor(() => expect(names()).toEqual(['gamma.log']));
  const undo = screen.getByRole('button', { name: 'Undo move' });
  await waitFor(() => expect((undo as HTMLButtonElement).disabled).toBe(false));
  await fireEvent.click(undo);
  await waitFor(() => expect(argsOf('undo_stack_move')).toEqual([{ undoMoveId: 'undo-1' }]));
});

it('progress: only events carrying the active operation id drive the status; stale ids are ignored; completion settles', async () => {
  await open();
  await pick('alpha.txt');
  const gate = deferred<unknown>();
  overrides.set('paste_stack_items', () => gate.promise);
  await fireEvent.keyDown(window, { key: 'c', ctrlKey: true });
  await waitFor(() => expect(calls('copy_stack_items')).toHaveLength(1));
  await fireEvent.keyDown(window, { key: 'v', ctrlKey: true });
  await waitFor(() => expect(calls('paste_stack_items')).toHaveLength(1));
  const operationId = argsOf('paste_stack_items')[0].operationId as string;
  const base = { operation: 'paste', determinate: true, startedAt: 0, updatedAt: 1, elapsedMs: 10 };
  await emit('stack-operation:progress', { ...base, operationId: 'someone-else', phase: 'copying', message: 'FOREIGN', totalFiles: 9, completedFiles: 9 });
  expect(statusText()).not.toContain('FOREIGN');
  await emit('stack-operation:progress', { ...base, operationId, phase: 'copying', totalFiles: 4, completedFiles: 1, totalBytes: 2048, completedBytes: 512 });
  await waitFor(() => expect(statusText()).toContain('1 / 4 files'));
  expect(screen.getByRole('progressbar')).toBeTruthy();
  await emit('stack-operation:progress', { ...base, operationId, phase: 'copying', totalFiles: 4, completedFiles: 3 });
  await waitFor(() => expect(statusText()).toContain('3 / 4 files'));
  // Paste is a busy operation: another paste is refused with guidance and never reaches IPC.
  await fireEvent.keyDown(window, { key: 'v', ctrlKey: true });
  await waitFor(() => expect(statusText()).toContain('File operation busy. Try Paste again when it finishes.'));
  expect(calls('paste_stack_items')).toHaveLength(1);
  gate.resolve({ pasted: [`${root}\\alpha.txt - Copy`], failures: [], undoMoveId: null });
  await waitFor(() => expect(statusText()).toContain('Paste complete'));
});

it('paste failure surfaces the backend message as a failed operation; partial failures name the first reason and the remainder count', async () => {
  await open();
  await pick('alpha.txt');
  await fireEvent.keyDown(window, { key: 'c', ctrlKey: true });
  overrides.set('paste_stack_items', () => Promise.reject(new Error('Disk full')));
  click('Paste into current folder');
  await waitFor(() => expect(statusText()).toContain('Disk full'));
  overrides.set('paste_stack_items', () => ({ pasted: [], failures: [{ path: alpha, message: 'locked' }, { path: beta, message: 'denied' }], undoMoveId: null }));
  click('Paste into current folder');
  await waitFor(() => expect(statusText()).toContain('Paste completed with 2 failures: locked and 1 more'));
});

it('a native failed progress event reports the operation failure text', async () => {
  await open();
  await pick('alpha.txt');
  const gate = deferred<unknown>();
  overrides.set('paste_stack_items', () => gate.promise);
  await fireEvent.keyDown(window, { key: 'v', ctrlKey: true });
  await waitFor(() => expect(calls('paste_stack_items')).toHaveLength(1));
  const operationId = argsOf('paste_stack_items')[0].operationId;
  await emit('stack-operation:progress', { operationId, operation: 'paste', phase: 'failed', determinate: false, startedAt: 0, updatedAt: 1, elapsedMs: 5, error: 'Source vanished' });
  await waitFor(() => expect(statusText()).toContain('Source vanished'));
  gate.resolve({ pasted: [], failures: [], undoMoveId: null });
});

// ---------------------------------------------------------------- drops
it('native OS drop copies the dropped paths into the current folder (copy IPC, then paste, then refresh)', async () => {
  await open();
  nativeDrop(['C:\\outside\\report.pdf']);
  await waitFor(() => expect(argsOf('copy_stack_items')).toEqual([{ paths: ['C:\\outside\\report.pdf'] }]));
  await waitFor(() => expect(argsOf('paste_stack_items')[0]?.destination).toBe(root));
  expect(order('copy_stack_items', 'paste_stack_items')).toEqual(['copy_stack_items', 'paste_stack_items']);
});

it('HTML drop on a folder row copies by default and moves with Shift; a drop on a file row falls through to the current folder', async () => {
  await open();
  const payload = JSON.stringify([alpha]);
  const dataTransfer = { getData: (type: string) => (type === 'application/x-jasonshell-stack-paths' ? payload : ''), types: ['application/x-jasonshell-stack-paths'], files: [], dropEffect: 'none' };
  await fireEvent.drop(rowOf('beta.txt'), { dataTransfer });
  await waitFor(() => expect(argsOf('paste_stack_items').map((a) => a.destination)).toEqual([root]));
  await waitFor(() => expect(statusText()).toContain('Paste complete'));
  await fireEvent.drop(rowOf('sub'), { dataTransfer });
  await waitFor(() => expect(argsOf('paste_stack_items').map((a) => a.destination)).toEqual([root, sub]));
  await waitFor(() => expect((screen.getByRole('button', { name: 'Paste into current folder' }) as HTMLButtonElement).disabled).toBe(false));
  const shiftDrop = new Event('drop', { bubbles: true, cancelable: true });
  Object.defineProperties(shiftDrop, { dataTransfer: { value: dataTransfer }, shiftKey: { value: true } });
  rowOf('sub').dispatchEvent(shiftDrop);
  await waitFor(() => expect(argsOf('cut_stack_items')).toEqual([{ paths: [alpha] }]));
});

it('hiding the popup while a delete is pending dismisses the confirmation without deleting', async () => {
  await open();
  await pick('alpha.txt');
  await fireEvent.keyDown(window, { key: 'Delete' });
  await screen.findByRole('alertdialog');
  Object.defineProperty(document, 'hidden', { configurable: true, get: () => true });
  document.dispatchEvent(new Event('visibilitychange'));
  await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
  delete (document as unknown as Record<string, unknown>).hidden;
  expect(calls('delete_stack_items')).toHaveLength(0);
  expect(windowState.visible).toBe(true);
});
