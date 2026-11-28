import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { argsOf, calls, emit, ledger, overrides, resetHarness, root, setFolder } from '../support/stackSurfaceHarness';

vi.mock('@tauri-apps/api/core', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/event', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/window', async () => import('../support/stackSurfaceHarness'));
// Substitute only CodeMirror's DOM adapter; the real editor pane, dirty guard and confirm dialog stay mounted.
vi.mock('../../src/features/stack-browser/stackTextEditorAdapter', () => ({
  createStackTextEditorAdapter: ({ parent, content, baseline, onChange }: { parent: HTMLElement; content: string; baseline: () => string; onChange: (change: { dirty: boolean; text: () => string }) => void }) => {
    const input = document.createElement('textarea');
    input.setAttribute('aria-label', 'Fixture draft');
    input.value = content;
    input.oninput = () => onChange({ dirty: input.value !== baseline(), text: () => input.value });
    parent.append(input);
    return { destroy: () => input.remove(), focusAtStart: () => input.focus(), setFont: () => {} };
  }
}));

import StackPopupSurface from '../../src/components/StackPopupSurface.svelte';

// Editor dirty-exit guards across every exit route, window close/hide lifecycle, folder-watch lifecycle on navigation,
// and popup resize. Visible UI + IPC ledger only.
let requestCounter = 0;
const docs = `${root}\\docs`;
const note = `${root}\\note.txt`;
beforeEach(() => {
  resetHarness();
  setFolder(root, [['docs', 'folder'], ['note.txt', 'file'], ['pic.png', 'file']]);
  setFolder(docs, [['inside.txt', 'file']]);
  overrides.set('read_stack_basic_text_file', ({ path }) => ({ path, content: 'saved text', byteLength: 10, identity: 'id-1' }));
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} });
});
afterEach(() => vi.unstubAllGlobals());

const pathBox = () => screen.getByRole('textbox', { name: 'Current folder path' }) as HTMLInputElement;
async function open() {
  render(StackPopupSurface);
  await screen.findByText('note.txt');
  await waitFor(() => expect(pathBox().value).toBe(root));
}
async function openDirtyEditor() {
  await open();
  await fireEvent.dblClick(screen.getByText('note.txt'));
  const draft = await screen.findByRole('textbox', { name: 'Fixture draft' }) as HTMLTextAreaElement;
  expect(draft.value).toBe('saved text');
  await fireEvent.input(draft, { target: { value: 'unsaved edits' } });
  return draft;
}
const dialog = () => screen.findByRole('alertdialog');
const hidden = () => calls('hide_stack_popup').length;

it('opening a text file reads it through the basic-text IPC and shows the editor; non-text files never open the editor', async () => {
  await open();
  await fireEvent.dblClick(screen.getByText('pic.png'));
  await waitFor(() => expect(argsOf('open_stack_item')).toEqual([{ path: `${root}\\pic.png` }]));
  expect(screen.queryByRole('textbox', { name: 'Fixture draft' })).toBeNull();
  await fireEvent.dblClick(screen.getByText('note.txt'));
  await screen.findByRole('textbox', { name: 'Fixture draft' });
  expect(argsOf('read_stack_basic_text_file')).toEqual([{ path: note }]);
  expect(screen.queryByRole('grid', { name: 'Folder details' })).toBeNull();
});

it('clean editor closes through its close button back to the folder grid with no confirmation or save', async () => {
  await open();
  await fireEvent.dblClick(screen.getByText('note.txt'));
  await fireEvent.click(await screen.findByRole('button', { name: 'Close editor and return to folder' }));
  await screen.findByRole('grid', { name: 'Folder details' });
  expect(screen.queryByRole('alertdialog')).toBeNull();
  expect(calls('save_stack_basic_text_file')).toHaveLength(0);
  expect(hidden()).toBe(0);
});

it.each([
  ['typed path', async () => { await fireEvent.input(pathBox(), { target: { value: docs } }); await fireEvent.submit(pathBox().form!); }],
  ['breadcrumb', async () => { await fireEvent.click(screen.getByRole('button', { name: 'fx' })); }],
  ['open request event', async () => { await emit('stack-popup:open', { path: docs, requestId: `guarded-${++requestCounter}` }); }],
  ['window close request', async () => { await emit('stack-popup:close-requested'); }]
] as const)('dirty editor: %s waits for confirmation; Cancel keeps the draft, Discard completes the route', async (route, act) => {
  const reads = () => calls('read_stack_folder').length;
  const draft = await openDirtyEditor();
  const readsBefore = reads();
  await act();
  const prompt = await dialog();
  expect(prompt.textContent).toContain('Discard unsaved draft?');
  expect(reads()).toBe(readsBefore);
  expect(hidden()).toBe(0);
  await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(screen.queryByRole('alertdialog')).toBeNull();
  expect((screen.getByRole('textbox', { name: 'Fixture draft' }) as HTMLTextAreaElement).value).toBe('unsaved edits');
  expect(draft.isConnected).toBe(true);
  await act();
  await fireEvent.click(within(await dialog()).getByRole('button', { name: 'Discard' }));
  if (route === 'window close request') await waitFor(() => expect(hidden()).toBe(1));
  else await waitFor(() => expect(pathBox().value).toBe(docs === `${root}\\docs` && route !== 'breadcrumb' ? docs : root));
  expect(screen.queryByRole('textbox', { name: 'Fixture draft' })).toBeNull();
  expect(calls('save_stack_basic_text_file')).toHaveLength(0);
});

it('Escape on the folder grid asks the popup to hide and retires the folder watch first; Escape with a menu open only closes the menu', async () => {
  await open();
  await waitFor(() => expect(calls('start_stack_folder_watch')).toHaveLength(1));
  await fireEvent.contextMenu(screen.getByText('pic.png'));
  await screen.findByRole('menuitem', { name: 'Copy Path' });
  await fireEvent.keyDown(window, { key: 'Escape' });
  await waitFor(() => expect(screen.queryByRole('menuitem', { name: 'Copy Path' })).toBeNull());
  expect(hidden()).toBe(0);
  await fireEvent.keyDown(window, { key: 'Escape' });
  await waitFor(() => expect(hidden()).toBe(1));
  expect(calls('stop_stack_folder_watch')).toHaveLength(1);
});

it('the Close button hides the popup once; a hide failure is swallowed without breaking the surface', async () => {
  await open();
  overrides.set('hide_stack_popup', () => Promise.reject(new Error('native hide failed')));
  vi.spyOn(console, 'error').mockImplementation(() => undefined);
  await fireEvent.click(screen.getByRole('button', { name: 'Close stack browser' }));
  await waitFor(() => expect(hidden()).toBe(1));
  expect(screen.getByRole('grid', { name: 'Folder details' })).toBeTruthy();
});

it('folder watch follows navigation: old watch stopped, new path watched; closed event retires the watch', async () => {
  await open();
  await waitFor(() => expect(argsOf('start_stack_folder_watch')).toEqual([{ path: root }]));
  await fireEvent.dblClick(screen.getByText('docs'));
  await waitFor(() => expect(pathBox().value).toBe(docs));
  await waitFor(() => expect(argsOf('start_stack_folder_watch').map((args) => args.path)).toEqual([root, docs]));
  await waitFor(() => expect(argsOf('stop_stack_folder_watch')).toEqual([{ watchId: 'watch-1' }]));
  await emit('stack-popup:closed');
  await waitFor(() => expect(argsOf('stop_stack_folder_watch')).toEqual([{ watchId: 'watch-1' }, { watchId: 'watch-2' }]));
});

it('a change event for the active watch refreshes rows; an event for any other watch id is ignored', async () => {
  await open();
  await waitFor(() => expect(calls('start_stack_folder_watch')).toHaveLength(1));
  const before = calls('read_stack_folder').length;
  await emit('stack-popup:folder-changed', { watchId: 'someone-elses' });
  await new Promise((resolve) => setTimeout(resolve, 40));
  expect(calls('read_stack_folder').length).toBe(before);
  setFolder(root, [['docs', 'folder'], ['note.txt', 'file'], ['pic.png', 'file'], ['fresh.txt', 'file']]);
  await emit('stack-popup:folder-changed', { watchId: 'watch-1' });
  await screen.findByText('fresh.txt');
});

it('resize grip drags request popup sizes and persist exactly the final size on release', async () => {
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => window.setTimeout(() => callback(0), 0));
  await open();
  const grip = screen.getByRole('button', { name: 'Resize Stack Browser' });
  Object.assign(grip, { setPointerCapture: () => {}, releasePointerCapture: () => {} });
  const pointer = (type: string, x: number, y: number) => {
    const event = new MouseEvent(type, { clientX: x, clientY: y, bubbles: true, cancelable: true });
    Object.defineProperty(event, 'pointerId', { value: 7 });
    return event;
  };
  grip.dispatchEvent(pointer('pointerdown', 100, 100));
  window.dispatchEvent(pointer('pointermove', 160, 140));
  window.dispatchEvent(pointer('pointerup', 200, 180));
  await waitFor(() => expect(calls('resize_stack_popup').length).toBeGreaterThan(0));
  const resizes = argsOf('resize_stack_popup');
  expect(resizes.at(-1)).toMatchObject({ persist: true });
  expect(resizes.filter((args) => args.persist === true)).toHaveLength(1);
  const first = resizes[0] as { width: number; height: number };
  const last = resizes.at(-1) as { width: number; height: number };
  expect(last.width).toBeGreaterThanOrEqual(first.width);
  expect(ledger.some(({ command }) => /delete|paste/.test(command))).toBe(false);
});
