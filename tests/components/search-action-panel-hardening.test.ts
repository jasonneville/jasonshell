// Tier 3 item 3 hardening (component, mocked IPC): a held Enter or a double click can never confirm a danger action.
// Only a considered second press does, and only with the token Rust issued for the first.
import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import SearchPanelSurface from '../../src/components/SearchPanelSurface.svelte';
import type { SearchPanelPayload, SearchPanelResult } from '../../src/lib/searchPanel';
import { tauriMocks } from './setup';

type Handler = (event: { payload: unknown }) => void;
const flushRelay = () => new Promise<void>((resolve) => setTimeout(resolve, 0));
const action = (id: string, label: string, danger = false) => ({ id, label, shortcutHint: null, danger });
const WINDOW_ACTIONS = [action('focus', 'Focus window'), action('minimize', 'Minimize'), action('requestClose', 'Close window', true)];
const row = { id: 'window:4660', kind: 'window', title: 'Notes - Editor', providerId: 'openWindows', recordKey: 'window:4660', subtitle: '', terms: '', priority: 0 } as SearchPanelResult;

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
  for (const [name, descriptor] of popoverDescriptors) {
    if (descriptor) Object.defineProperty(HTMLElement.prototype, name, descriptor);
    else Reflect.deleteProperty(HTMLElement.prototype, name);
  }
});

async function mount() {
  const tauri = tauriMocks();
  const handlers = new Map<string, Handler>();
  const payload: SearchPanelPayload = { query: 'notes', results: [row], selectedIndex: 0, statusMessage: '', presentation: 'centered', phase: 'complete', sequence: 3 };
  tauri.listen.mockImplementation(async (name: string, callback: Handler) => { handlers.set(name, callback); return vi.fn(); });
  tauri.invoke.mockImplementation(async (command: string) => {
    if (command === 'get_search_panel_payload') return payload;
    if (command === 'list_search_result_actions') return WINDOW_ACTIONS;
    return null;
  });
  const view = render(SearchPanelSurface);
  const input = await view.findByRole('combobox', { name: 'Search Everything' });
  await waitFor(() => expect(within(view.getByRole('listbox', { name: 'Search results' })).getAllByRole('option')).toHaveLength(1));
  (input as HTMLInputElement).focus();
  await fireEvent.keyDown(input, { key: 'k', ctrlKey: true });
  const dialog = await view.findByRole('dialog', { name: 'Result actions' });
  await within(dialog).findAllByRole('option');
  const box = within(dialog).getByRole('combobox', { name: 'Filter actions' });
  const runs = () => tauri.emitTo.mock.calls.filter((args) => args[1] === 'search-panel:action').map((args) => args[2] as Record<string, unknown>);
  const answer = (index: number, response: unknown) => handlers.get('search-panel:action-result')!({ payload: { requestId: runs()[index].requestId, response } });
  const closeOption = () => within(dialog).getAllByRole('option').find((option) => option.textContent?.includes('Close window'))!;
  return { view, dialog, box, runs, answer, closeOption };
}

async function askToClose(ctx: Awaited<ReturnType<typeof mount>>) {
  await fireEvent.keyDown(ctx.box, { key: 'End' });
  await fireEvent.keyDown(ctx.box, { key: 'Enter' });
  await flushRelay();
  expect(ctx.runs()).toHaveLength(1);
  ctx.answer(0, { outcome: 'needsConfirmation', token: 'tok-1', prompt: 'Close Notes?' });
  await waitFor(() => expect(within(ctx.dialog).getByRole('status').textContent).toContain('Press Enter again'));
}

it('a held Enter (auto-repeat) never runs an action, so it cannot confirm a danger action', async () => {
  const ctx = await mount();
  await fireEvent.keyDown(ctx.box, { key: 'End' });
  await fireEvent.keyDown(ctx.box, { key: 'Enter', repeat: true });
  await flushRelay();
  expect(ctx.runs()).toHaveLength(0);
  await fireEvent.keyDown(ctx.box, { key: 'Enter' });
  await flushRelay();
  expect(ctx.runs()).toHaveLength(1);
});

it('repeats of Enter after a confirmation was asked for do not spend the token', async () => {
  const ctx = await mount();
  await askToClose(ctx);
  for (let repeat = 0; repeat < 5; repeat += 1) await fireEvent.keyDown(ctx.box, { key: 'Enter', repeat: true });
  await flushRelay();
  expect(ctx.runs(), 'no second relay and so no token spent').toHaveLength(1);
  expect(ctx.closeOption().getAttribute('data-confirming')).toBe('true');
  await fireEvent.keyDown(ctx.box, { key: 'Enter' });
  await flushRelay();
  expect(ctx.runs()).toHaveLength(2);
  expect(ctx.runs()[1]).toMatchObject({ actionId: 'requestClose', confirmationToken: 'tok-1' });
});

it('a double click on a danger option asks once and the second half of the click does not confirm', async () => {
  const ctx = await mount();
  await fireEvent.click(ctx.closeOption(), { detail: 1 });
  await flushRelay();
  expect(ctx.runs()).toHaveLength(1);
  ctx.answer(0, { outcome: 'needsConfirmation', token: 'tok-1', prompt: 'Close Notes?' });
  await waitFor(() => expect(ctx.closeOption().getAttribute('data-confirming')).toBe('true'));
  await fireEvent.click(ctx.closeOption(), { detail: 2 });
  await flushRelay();
  expect(ctx.runs(), 'detail 2 is the second half of a double click').toHaveLength(1);
  await fireEvent.click(ctx.closeOption(), { detail: 1 });
  await flushRelay();
  expect(ctx.runs()).toHaveLength(2);
  expect(ctx.runs()[1].confirmationToken).toBe('tok-1');
});

it('the second half of a double click never starts an action', async () => {
  const ctx = await mount();
  await fireEvent.click(ctx.closeOption(), { detail: 2 });
  await flushRelay();
  expect(ctx.runs()).toHaveLength(0);
});

it('moving the choice drops the token so the next Enter is a fresh ask', async () => {
  const ctx = await mount();
  await askToClose(ctx);
  await fireEvent.keyDown(ctx.box, { key: 'ArrowUp' });
  await waitFor(() => expect(ctx.closeOption().getAttribute('data-confirming')).toBeNull());
  await fireEvent.keyDown(ctx.box, { key: 'ArrowDown' });
  await fireEvent.keyDown(ctx.box, { key: 'Enter' });
  await flushRelay();
  expect(ctx.runs()[1].actionId).toBe('requestClose');
  expect(ctx.runs()[1].confirmationToken, 'a fresh ask, not the old token').toBeUndefined();
});
