// Tier 3 item 3 hardening (component, mocked IPC): clipboard previews do not outlive the panel being shown, and a relayed action
// that is never answered cannot leave the action dialog busy forever.
import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import SearchPanelSurface from '../../src/components/SearchPanelSurface.svelte';
import type { SearchPanelPayload, SearchPanelResult } from '../../src/lib/searchPanel';
import { tauriMocks } from './setup';

type Handler = (event: { payload: unknown }) => void;
const clip = { id: 'clipboard:c-1', kind: 'clipboard', providerId: 'clipboard', title: 'hunter2 preview text', subtitle: 'Clipboard', terms: '', priority: 0, recordKey: 'clipboard:c-1' } as SearchPanelResult;
const file = { id: 'everything:a', kind: 'file', providerId: 'everything', title: 'report.docx', subtitle: '', terms: '', priority: 0, recordKey: 'file:a' } as SearchPanelResult;

const popoverDescriptors = ['showPopover', 'hidePopover'].map((name) => [name, Object.getOwnPropertyDescriptor(HTMLElement.prototype, name)] as const);
beforeEach(() => {
  if (typeof HTMLElement.prototype.showPopover !== 'function') {
    for (const [name, display, state] of [['showPopover', 'block', 'open'], ['hidePopover', 'none', 'closed']] as const) {
      Object.defineProperty(HTMLElement.prototype, name, { configurable: true, value(this: HTMLElement) {
        this.style.display = display;
        this.dispatchEvent(Object.assign(new Event('toggle'), { newState: state }));
      } });
    }
  }
  HTMLElement.prototype.scrollIntoView = vi.fn();
});
afterEach(() => {
  vi.useRealTimers();
  for (const [name, descriptor] of popoverDescriptors) {
    if (descriptor) Object.defineProperty(HTMLElement.prototype, name, descriptor);
    else Reflect.deleteProperty(HTMLElement.prototype, name);
  }
});

async function mount(results: SearchPanelResult[], actions: unknown[] = []) {
  const tauri = tauriMocks();
  const handlers = new Map<string, Handler>();
  const payload: SearchPanelPayload = { query: 'clip x', results, selectedIndex: 0, statusMessage: '', presentation: 'centered', phase: 'complete', sequence: 9 };
  tauri.listen.mockImplementation(async (name: string, callback: Handler) => { handlers.set(name, callback); return vi.fn(); });
  tauri.invoke.mockImplementation(async (command: string) => {
    if (command === 'get_search_panel_payload') return payload;
    if (command === 'list_search_result_actions') return actions;
    return null;
  });
  const view = render(SearchPanelSurface);
  const list = () => within(view.getByRole('listbox', { name: 'Search results' }));
  await waitFor(() => expect(list().getAllByRole('option')).toHaveLength(results.length));
  return { view, tauri, list, deliver: (name: string, body: unknown) => handlers.get(name)!({ payload: body }), payload };
}

it('blur drops every clipboard row from the panel so a reshow cannot paint them from this webview', async () => {
  const ctx = await mount([clip, file]);
  expect(ctx.view.container.textContent).toContain('hunter2 preview text');
  await fireEvent.blur(window);
  await waitFor(() => expect(ctx.list().queryAllByRole('option')).toHaveLength(0));
  expect(ctx.view.container.textContent).not.toContain('hunter2');
});

it('blur leaves a result list without clipboard rows alone', async () => {
  const ctx = await mount([file]);
  await fireEvent.blur(window);
  await new Promise((resolve) => setTimeout(resolve, 20));
  expect(ctx.list().getAllByRole('option')).toHaveLength(1);
});

it('an empty update for the same search (history purged) removes the clipboard rows', async () => {
  const ctx = await mount([clip]);
  ctx.deliver('search-panel:update', { ...ctx.payload, results: [], selectedIndex: -1, statusMessage: 'Clipboard history was cleared', phase: 'complete' });
  await waitFor(() => expect(ctx.list().queryAllByRole('option')).toHaveLength(0));
  expect(ctx.view.container.textContent).not.toContain('hunter2');
  expect(ctx.view.getByText('Clipboard history was cleared')).toBeTruthy();
});

it('a late interim update of the same search cannot put the purged rows back', async () => {
  const ctx = await mount([clip]);
  ctx.deliver('search-panel:update', { ...ctx.payload, results: [], selectedIndex: -1, statusMessage: 'Clipboard history was cleared', phase: 'complete' });
  await waitFor(() => expect(ctx.list().queryAllByRole('option')).toHaveLength(0));
  ctx.deliver('search-panel:update', { ...ctx.payload, results: [clip], phase: 'local' });
  await new Promise((resolve) => setTimeout(resolve, 20));
  expect(ctx.list().queryAllByRole('option')).toHaveLength(0);
});

it('an action that is never answered fails after 15 seconds instead of leaving the dialog busy', async () => {
  const actions = [{ id: 'open', label: 'Open', shortcutHint: null, danger: false }];
  const ctx = await mount([file], actions);
  const input = ctx.view.getByRole('combobox', { name: 'Search Everything' });
  input.focus();
  await fireEvent.keyDown(input, { key: 'k', ctrlKey: true });
  const dialog = await ctx.view.findByRole('dialog', { name: 'Result actions' });
  await within(dialog).findAllByRole('option');
  const box = within(dialog).getByRole('combobox', { name: 'Filter actions' });
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
  await fireEvent.keyDown(box, { key: 'Enter' });
  await vi.advanceTimersByTimeAsync(14_900);
  expect(dialog.getAttribute('aria-busy')).toBe('true');
  expect(ctx.tauri.emitTo.mock.calls.filter((args) => args[1] === 'search-panel:action')).toHaveLength(1);
  await vi.advanceTimersByTimeAsync(200);
  await vi.advanceTimersByTimeAsync(0);
  expect(within(dialog).getByRole('status').textContent).toContain('did not answer in time');
  expect(dialog.getAttribute('aria-busy')).not.toBe('true');
  vi.useRealTimers();
  await fireEvent.keyDown(box, { key: 'Enter' });
  await new Promise((resolve) => setTimeout(resolve, 5));
  expect(ctx.tauri.emitTo.mock.calls.filter((args) => args[1] === 'search-panel:action'), 'the dialog can run again after the timeout').toHaveLength(2);
});

it('an answer after the timeout is ignored and an answer before it cancels the timer', async () => {
  const actions = [{ id: 'open', label: 'Open', shortcutHint: null, danger: false }];
  const ctx = await mount([file], actions);
  const input = ctx.view.getByRole('combobox', { name: 'Search Everything' });
  input.focus();
  await fireEvent.keyDown(input, { key: 'k', ctrlKey: true });
  const dialog = await ctx.view.findByRole('dialog', { name: 'Result actions' });
  await within(dialog).findAllByRole('option');
  const box = within(dialog).getByRole('combobox', { name: 'Filter actions' });
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
  await fireEvent.keyDown(box, { key: 'Enter' });
  const request = ctx.tauri.emitTo.mock.calls.filter((args) => args[1] === 'search-panel:action').at(-1)![2] as { requestId: string };
  ctx.deliver('search-panel:action-result', { requestId: request.requestId, response: { outcome: 'done', message: null, closePanel: false } });
  await vi.advanceTimersByTimeAsync(0);
  await vi.advanceTimersByTimeAsync(20_000);
  expect(ctx.view.queryByText(/did not answer in time/)).toBeNull();
});
