// Tier 3 item 3 (U1) RED component tests (mocked IPC): the Ctrl+K result action panel inside SearchPanelSurface.
// Contract: item-3-contract U1. Rust owns the action list (`list_search_result_actions`, search-panel only) and the run
// (`run_search_result_action`, top bar only). The panel relays `search-panel:action` to the top bar and receives the outcome as
// `search-panel:action-result { requestId, response }`. Real top-layer/focus/native behaviour is covered by the browser fixture.
import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import SearchPanelSurface from '../../src/components/SearchPanelSurface.svelte';
import type { SearchPanelPayload, SearchPanelResult } from '../../src/lib/searchPanel';
import { tauriMocks } from './setup';

type Handler = (event: { payload: unknown }) => void;
type Action = { id: string; label: string; shortcutHint: string | null; danger: boolean };

const flushRelay = () => new Promise<void>((resolve) => setTimeout(resolve, 0));
const a = (id: string, label: string, danger = false, shortcutHint: string | null = null): Action => ({ id, label, shortcutHint, danger });

const FILE_ACTIONS = [a('open', 'Open', false, 'Enter'), a('openFileLocation', 'Open file location'), a('copyPath', 'Copy path', false, 'Ctrl+Shift+C'), a('copyName', 'Copy name')];
const WINDOW_ACTIONS = [a('focus', 'Focus window'), a('minimize', 'Minimize'), a('maximize', 'Maximize'), a('snapLeft', 'Snap left'), a('requestClose', 'Close window', true)];

const rows: SearchPanelResult[] = [
  { id: 'everything:report', kind: 'file', title: 'report.docx', providerId: 'everything', path: 'C:\\data\\report.docx', recordKey: 'file:report' },
  { id: 'window:4660', kind: 'window', title: 'Notes - Editor', providerId: 'openWindows', recordKey: 'window:4660' },
  { id: 'everything:budget', kind: 'file', title: 'budget.xlsx', providerId: 'everything', path: 'C:\\data\\budget.xlsx', recordKey: 'file:budget' }
].map((row) => ({ subtitle: '', terms: '', priority: 0, ...row })) as SearchPanelResult[];

const popoverDescriptors = ['showPopover', 'hidePopover'].map((name) => [name, Object.getOwnPropertyDescriptor(HTMLElement.prototype, name)] as const);
beforeEach(() => {
  if (typeof HTMLElement.prototype.showPopover === 'function') return;
  for (const [name, display, state] of [['showPopover', 'block', 'open'], ['hidePopover', 'none', 'closed']] as const) {
    Object.defineProperty(HTMLElement.prototype, name, { configurable: true, value(this: HTMLElement) {
      this.style.display = display;
      this.dispatchEvent(Object.assign(new Event('toggle'), { newState: state }));
    } });
  }
  HTMLElement.prototype.scrollIntoView = vi.fn();
});
afterEach(() => {
  for (const [name, descriptor] of popoverDescriptors) {
    if (descriptor) Object.defineProperty(HTMLElement.prototype, name, descriptor);
    else Reflect.deleteProperty(HTMLElement.prototype, name);
  }
});

async function mount(options: { selectedIndex?: number; presentation?: 'centered' | 'anchored'; actionsFor?: (id: string) => Action[] | Promise<Action[]> } = {}) {
  const tauri = tauriMocks();
  const handlers = new Map<string, Handler>();
  const base: SearchPanelPayload = { query: 'rep', results: rows, selectedIndex: options.selectedIndex ?? 0, statusMessage: '', presentation: options.presentation ?? 'centered', phase: 'complete', sequence: 7 };
  let current = base;
  const actionsFor = options.actionsFor ?? ((id: string) => (id.startsWith('window:') ? WINDOW_ACTIONS : FILE_ACTIONS));
  tauri.listen.mockImplementation(async (name: string, callback: Handler) => { handlers.set(name, callback); return vi.fn(); });
  tauri.invoke.mockImplementation(async (command: string, args?: { request?: { resultId: string } }) => {
    if (command === 'get_search_panel_payload') return current;
    if (command === 'list_search_result_actions') return actionsFor(args!.request!.resultId);
    return null;
  });
  const view = render(SearchPanelSurface);
  await waitFor(() => expect(within(view.getByRole('listbox', { name: 'Search results' })).getAllByRole('option')).toHaveLength(rows.length));
  // The anchored presentation has no query input in this window: keys arrive on a focused result row instead.
  const input = (view.queryByRole('combobox', { name: 'Search Everything' }) ?? view.container) as HTMLInputElement;
  input.focus?.();
  const deliver = (name: string, payload: unknown) => handlers.get(name)!({ payload });
  return {
    view, tauri, input, deliver,
    update: (changes: Partial<SearchPanelPayload>) => { current = { ...current, ...changes }; deliver('search-panel:update', current); },
    listCalls: () => tauri.invoke.mock.calls.filter(([command]) => command === 'list_search_result_actions'),
    relayed: (event = 'search-panel:action') => tauri.emitTo.mock.calls.filter((args) => args[1] === event).map((args) => args[2] as Record<string, unknown>),
    ctrlK: () => fireEvent.keyDown(input, { key: 'k', ctrlKey: true })
  };
}
type Mounted = Awaited<ReturnType<typeof mount>>;

const dialog = (view: Mounted['view']) => view.queryByRole('dialog', { name: 'Result actions' });
async function openPanel(ctx: Mounted) {
  await ctx.ctrlK();
  const panel = await ctx.view.findByRole('dialog', { name: 'Result actions' });
  await within(panel).findAllByRole('option');
  return panel;
}
const filterBox = (panel: HTMLElement) => within(panel).getByRole('combobox', { name: 'Filter actions' }) as HTMLInputElement;
const optionNames = (panel: HTMLElement) => within(panel).getAllByRole('option').map((option) => option.textContent?.replace(/\s+/g, ' ').trim());

// ---- open / close -----------------------------------------------------------------------------

it('Ctrl+K opens the action dialog for the selected row, asks Rust for its actions once and focuses the filter', async () => {
  const ctx = await mount();
  expect(dialog(ctx.view)).toBeNull();
  const panel = await openPanel(ctx);
  expect(ctx.listCalls()).toHaveLength(1);
  expect(ctx.listCalls()[0][1]).toEqual({ request: { resultId: 'everything:report', recordKey: 'file:report', sequence: 7 } });
  expect(optionNames(panel)).toEqual(expect.arrayContaining([expect.stringContaining('Open file location'), expect.stringContaining('Copy path')]));
  expect(within(panel).getAllByRole('option')).toHaveLength(FILE_ACTIONS.length);
  await waitFor(() => expect(document.activeElement).toBe(filterBox(panel)));
  ctx.view.unmount();
});

it('Ctrl+K does nothing when no row is selected or the list is empty', async () => {
  const none = await mount({ selectedIndex: -1 });
  await none.update({ results: [], selectedIndex: -1 });
  await none.ctrlK();
  await flushRelay();
  expect(dialog(none.view)).toBeNull();
  expect(none.listCalls()).toHaveLength(0);
  none.view.unmount();
});

it('Ctrl+K toggles: a second press closes the dialog and returns focus to the search input', async () => {
  const ctx = await mount();
  const panel = await openPanel(ctx);
  await fireEvent.keyDown(filterBox(panel), { key: 'k', ctrlKey: true });
  await waitFor(() => expect(dialog(ctx.view)).toBeNull());
  await waitFor(() => expect(document.activeElement).toBe(ctx.input));
  ctx.view.unmount();
});

it('Escape closes only the action panel: search stays open, no Escape relay, no hide; a second Escape hides as before', async () => {
  const ctx = await mount();
  const panel = await openPanel(ctx);
  await fireEvent.keyDown(filterBox(panel), { key: 'Escape' });
  await waitFor(() => expect(dialog(ctx.view)).toBeNull());
  await waitFor(() => expect(document.activeElement).toBe(ctx.input));
  await flushRelay();
  expect(ctx.tauri.emitTo.mock.calls.some((args) => args[1] === 'search-panel:key' && args[2] === 'Escape')).toBe(false);
  expect(ctx.tauri.invoke.mock.calls.some((args) => args[0] === 'hide_search_panel')).toBe(false);
  await fireEvent.keyDown(ctx.input, { key: 'Escape' });
  await flushRelay();
  expect(ctx.tauri.invoke.mock.calls.some((args) => args[0] === 'hide_search_panel')).toBe(true);
  ctx.view.unmount();
});

it('opens from a focused result row in the anchored presentation too', async () => {
  const ctx = await mount({ presentation: 'anchored' });
  const option = within(ctx.view.getByRole('listbox', { name: 'Search results' })).getAllByRole('option')[0];
  await fireEvent.keyDown(option, { key: 'k', ctrlKey: true });
  const panel = await ctx.view.findByRole('dialog', { name: 'Result actions' });
  expect(await within(panel).findAllByRole('option')).toHaveLength(FILE_ACTIONS.length);
  ctx.view.unmount();
});

// ---- accessibility ----------------------------------------------------------------------------

it('exposes dialog, combobox, listbox and option semantics with a single active option', async () => {
  const ctx = await mount();
  const panel = await openPanel(ctx);
  const box = filterBox(panel);
  const list = within(panel).getByRole('listbox', { name: 'Actions' });
  expect(box.getAttribute('aria-controls')).toBe(list.id);
  const options = within(list).getAllByRole('option');
  expect(options.filter((option) => option.getAttribute('aria-selected') === 'true')).toHaveLength(1);
  const active = document.getElementById(box.getAttribute('aria-activedescendant')!);
  expect(active).toBe(options[0]);
  expect(active?.getAttribute('aria-selected')).toBe('true');
  expect(within(panel).getByRole('status')).toBeTruthy();
  for (const option of options) expect(option.id).not.toBe('');
  ctx.view.unmount();
});

it('shows shortcut hints as kbd and marks only danger actions', async () => {
  const ctx = await mount({ selectedIndex: 1 });
  const panel = await openPanel(ctx);
  expect(within(panel).getAllByRole('option')).toHaveLength(WINDOW_ACTIONS.length);
  const danger = within(panel).getAllByRole('option').filter((option) => option.getAttribute('data-danger') === 'true');
  expect(danger).toHaveLength(1);
  expect(danger[0].textContent).toContain('Close window');
  ctx.view.unmount();
  const files = await mount();
  const filePanel = await openPanel(files);
  expect(filePanel.querySelectorAll('kbd').length).toBeGreaterThan(0);
  expect(filePanel.querySelector('[data-danger="true"]')).toBeNull();
  files.view.unmount();
});

// ---- filter and arrows ------------------------------------------------------------------------

it('typing filters case-insensitively by label and resets the active option to the first match', async () => {
  const ctx = await mount();
  const panel = await openPanel(ctx);
  await fireEvent.keyDown(filterBox(panel), { key: 'ArrowDown' });
  await fireEvent.input(filterBox(panel), { target: { value: 'COPY' } });
  await waitFor(() => expect(within(panel).getAllByRole('option')).toHaveLength(2));
  expect(optionNames(panel).join('|')).toMatch(/Copy path.*Copy name/);
  const first = within(panel).getAllByRole('option')[0];
  expect(first.getAttribute('aria-selected')).toBe('true');
  expect(filterBox(panel).getAttribute('aria-activedescendant')).toBe(first.id);
  await fireEvent.input(filterBox(panel), { target: { value: 'zzz' } });
  await waitFor(() => expect(within(panel).queryAllByRole('option')).toHaveLength(0));
  expect(within(panel).getByRole('status').textContent).toMatch(/no (matching )?actions/i);
  ctx.view.unmount();
});

it('Enter with no visible action runs nothing', async () => {
  const ctx = await mount();
  const panel = await openPanel(ctx);
  await fireEvent.input(filterBox(panel), { target: { value: 'zzz' } });
  await fireEvent.keyDown(filterBox(panel), { key: 'Enter' });
  await flushRelay();
  expect(ctx.relayed()).toHaveLength(0);
  ctx.view.unmount();
});

it('arrows and Home/End move the active option, wrapping at both ends', async () => {
  const ctx = await mount();
  const panel = await openPanel(ctx);
  const box = filterBox(panel);
  const activeLabel = () => document.getElementById(box.getAttribute('aria-activedescendant')!)?.textContent ?? '';
  expect(activeLabel()).toContain('Open');
  await fireEvent.keyDown(box, { key: 'ArrowDown' });
  expect(activeLabel()).toContain('Open file location');
  await fireEvent.keyDown(box, { key: 'ArrowUp' });
  await fireEvent.keyDown(box, { key: 'ArrowUp' });
  expect(activeLabel()).toContain('Copy name');
  await fireEvent.keyDown(box, { key: 'ArrowDown' });
  expect(activeLabel()).toMatch(/^Open(?! file)/);
  await fireEvent.keyDown(box, { key: 'End' });
  expect(activeLabel()).toContain('Copy name');
  await fireEvent.keyDown(box, { key: 'Home' });
  expect(activeLabel()).toMatch(/^Open(?! file)/);
  ctx.view.unmount();
});

it('while the panel is open the main input cannot move the selection or activate rows', async () => {
  const ctx = await mount();
  await openPanel(ctx);
  await fireEvent.keyDown(ctx.input, { key: 'ArrowDown' });
  await fireEvent.keyDown(ctx.input, { key: 'Enter' });
  await fireEvent.keyDown(ctx.input, { key: 'Enter', ctrlKey: true });
  await flushRelay();
  for (const event of ['search-panel:select', 'search-panel:activate', 'search-panel:pin-folder', 'search-panel:action']) {
    expect(ctx.relayed(event), event).toHaveLength(0);
  }
  ctx.view.unmount();
});

// ---- running actions --------------------------------------------------------------------------

it('Enter relays the active action to the top bar with the row identity, sequence and a request id', async () => {
  const ctx = await mount();
  const panel = await openPanel(ctx);
  await fireEvent.keyDown(filterBox(panel), { key: 'ArrowDown' });
  await fireEvent.keyDown(filterBox(panel), { key: 'Enter' });
  await flushRelay();
  const [request] = ctx.relayed();
  expect(request).toMatchObject({ resultId: 'everything:report', recordKey: 'file:report', sequence: 7, actionId: 'openFileLocation' });
  expect(typeof request.requestId).toBe('string');
  expect((request.requestId as string).length).toBeGreaterThan(0);
  expect(request.confirmationToken).toBeUndefined();
  expect(dialog(ctx.view), 'stays open until Rust answers').not.toBeNull();
  ctx.view.unmount();
});

it('a done response closes only the action panel and the search panel is left to the top bar', async () => {
  const ctx = await mount();
  const panel = await openPanel(ctx);
  await fireEvent.keyDown(filterBox(panel), { key: 'Enter' });
  await flushRelay();
  const [request] = ctx.relayed();
  ctx.deliver('search-panel:action-result', { requestId: request.requestId, response: { outcome: 'done', message: null, closePanel: true } });
  await waitFor(() => expect(dialog(ctx.view)).toBeNull());
  expect(ctx.tauri.invoke.mock.calls.some((args) => args[0] === 'hide_search_panel')).toBe(false);
  ctx.view.unmount();
});

it('a refused response keeps the panel open and announces the message in the live region', async () => {
  const ctx = await mount({ selectedIndex: 1 });
  const panel = await openPanel(ctx);
  await fireEvent.keyDown(filterBox(panel), { key: 'ArrowDown' });
  await fireEvent.keyDown(filterBox(panel), { key: 'ArrowDown' });
  await fireEvent.keyDown(filterBox(panel), { key: 'ArrowDown' });
  await fireEvent.keyDown(filterBox(panel), { key: 'Enter' });
  await flushRelay();
  const [request] = ctx.relayed();
  expect(request.actionId).toBe('snapLeft');
  ctx.deliver('search-panel:action-result', { requestId: request.requestId, response: { outcome: 'refused', code: 'elevated', message: 'This window runs as administrator and cannot be moved.' } });
  await waitFor(() => expect(within(panel).getByRole('status').textContent).toContain('runs as administrator'));
  expect(dialog(ctx.view)).not.toBeNull();
  ctx.view.unmount();
});

it('ignores results for an unknown or already answered request id', async () => {
  const ctx = await mount();
  const panel = await openPanel(ctx);
  await fireEvent.keyDown(filterBox(panel), { key: 'Enter' });
  await flushRelay();
  const [request] = ctx.relayed();
  ctx.deliver('search-panel:action-result', { requestId: 'someone-else', response: { outcome: 'done', message: null, closePanel: false } });
  expect(dialog(ctx.view)).not.toBeNull();
  ctx.deliver('search-panel:action-result', { requestId: request.requestId, response: { outcome: 'done', message: null, closePanel: false } });
  await waitFor(() => expect(dialog(ctx.view)).toBeNull());
  ctx.view.unmount();
});

it('request ids differ between runs', async () => {
  const ctx = await mount();
  for (let run = 0; run < 2; run += 1) {
    const panel = await openPanel(ctx);
    await fireEvent.keyDown(filterBox(panel), { key: 'Enter' });
    await flushRelay();
    ctx.deliver('search-panel:action-result', { requestId: ctx.relayed().at(-1)!.requestId, response: { outcome: 'done', message: null, closePanel: false } });
    await waitFor(() => expect(dialog(ctx.view)).toBeNull());
  }
  const ids = ctx.relayed().map((request) => request.requestId);
  expect(new Set(ids).size).toBe(2);
  ctx.view.unmount();
});

// ---- danger two-step --------------------------------------------------------------------------

async function startClose(ctx: Mounted) {
  const panel = await openPanel(ctx);
  await fireEvent.keyDown(filterBox(panel), { key: 'End' });
  await fireEvent.keyDown(filterBox(panel), { key: 'Enter' });
  await flushRelay();
  const [first] = ctx.relayed();
  expect(first.actionId).toBe('requestClose');
  expect(first.confirmationToken).toBeUndefined();
  ctx.deliver('search-panel:action-result', { requestId: first.requestId, response: { outcome: 'needsConfirmation', token: 'tok-1', prompt: 'Ask “Notes - Editor” to close?' } });
  await waitFor(() => expect(within(panel).getByRole('status').textContent).toContain('Press Enter again to confirm: Ask “Notes - Editor” to close?'));
  return panel;
}

it('a danger action needs a second Enter that carries the Rust-issued token', async () => {
  const ctx = await mount({ selectedIndex: 1 });
  const panel = await startClose(ctx);
  const confirming = within(panel).getAllByRole('option').find((option) => option.getAttribute('data-confirming') === 'true');
  expect(confirming?.textContent).toContain('Close window');
  expect(ctx.relayed()).toHaveLength(1);
  await fireEvent.keyDown(filterBox(panel), { key: 'Enter' });
  await flushRelay();
  expect(ctx.relayed()).toHaveLength(2);
  expect(ctx.relayed()[1]).toMatchObject({ actionId: 'requestClose', confirmationToken: 'tok-1', resultId: 'window:4660' });
  ctx.deliver('search-panel:action-result', { requestId: ctx.relayed()[1].requestId, response: { outcome: 'done', message: null, closePanel: true } });
  await waitFor(() => expect(dialog(ctx.view)).toBeNull());
  ctx.view.unmount();
});

it.each([
  ['an arrow key', (box: HTMLElement) => fireEvent.keyDown(box, { key: 'ArrowUp' })],
  ['typing in the filter', (box: HTMLElement) => fireEvent.input(box, { target: { value: 'min' } })]
])('%s cancels a pending confirmation without running anything', async (_name, interrupt) => {
  const ctx = await mount({ selectedIndex: 1 });
  const panel = await startClose(ctx);
  await interrupt(filterBox(panel));
  await waitFor(() => expect(panel.querySelector('[data-confirming="true"]')).toBeNull());
  await fireEvent.keyDown(filterBox(panel), { key: 'Enter' });
  await flushRelay();
  const runs = ctx.relayed();
  expect(runs.at(-1)!.actionId, 'Enter after cancelling runs the newly active action, not the dangerous one').not.toBe('requestClose');
  expect(runs.filter((request) => request.confirmationToken !== undefined)).toHaveLength(0);
  ctx.view.unmount();
});

it('Escape during a pending confirmation closes the panel and never runs the danger action', async () => {
  const ctx = await mount({ selectedIndex: 1 });
  const panel = await startClose(ctx);
  await fireEvent.keyDown(filterBox(panel), { key: 'Escape' });
  await waitFor(() => expect(dialog(ctx.view)).toBeNull());
  await flushRelay();
  expect(ctx.relayed()).toHaveLength(1);
  await ctx.ctrlK();
  const reopened = await ctx.view.findByRole('dialog', { name: 'Result actions' });
  await within(reopened).findAllByRole('option');
  expect(reopened.querySelector('[data-confirming="true"]'), 'a reopened panel starts without a stale confirmation').toBeNull();
  ctx.view.unmount();
});

it('a stale token that Rust refuses is shown and a fresh two-step is required', async () => {
  const ctx = await mount({ selectedIndex: 1 });
  const panel = await startClose(ctx);
  await fireEvent.keyDown(filterBox(panel), { key: 'Enter' });
  await flushRelay();
  ctx.deliver('search-panel:action-result', { requestId: ctx.relayed()[1].requestId, response: { outcome: 'refused', code: 'confirmationInvalid', message: 'Confirmation expired. Try again.' } });
  await waitFor(() => expect(within(panel).getByRole('status').textContent).toContain('Confirmation expired'));
  expect(panel.querySelector('[data-confirming="true"]')).toBeNull();
  await fireEvent.keyDown(filterBox(panel), { key: 'Enter' });
  await flushRelay();
  expect(ctx.relayed()[2].confirmationToken, 'a fresh first step carries no token').toBeUndefined();
  ctx.view.unmount();
});

// ---- streaming --------------------------------------------------------------------------------

it('a streaming payload that still contains the row keeps the dialog, the active action and does not refetch', async () => {
  const ctx = await mount();
  const panel = await openPanel(ctx);
  await fireEvent.keyDown(filterBox(panel), { key: 'ArrowDown' });
  await fireEvent.keyDown(filterBox(panel), { key: 'ArrowDown' });
  const before = document.getElementById(filterBox(panel).getAttribute('aria-activedescendant')!)?.textContent;
  const extra: SearchPanelResult = { ...rows[0], id: 'everything:new', recordKey: 'file:new', title: 'new.docx' };
  ctx.update({ results: [extra, rows[1], rows[0], rows[2]], selectedIndex: 2, phase: 'complete', statusMessage: 'more results' });
  await waitFor(() => expect(within(ctx.view.getByRole('listbox', { name: 'Search results' })).getAllByRole('option')).toHaveLength(4));
  expect(dialog(ctx.view)).not.toBeNull();
  expect(document.getElementById(filterBox(panel).getAttribute('aria-activedescendant')!)?.textContent).toBe(before);
  expect(ctx.listCalls()).toHaveLength(1);
  await fireEvent.keyDown(filterBox(panel), { key: 'Enter' });
  await flushRelay();
  expect(ctx.relayed()[0]).toMatchObject({ resultId: 'everything:report', recordKey: 'file:report', actionId: 'copyPath' });
  ctx.view.unmount();
});

it('a streaming payload that no longer contains the row closes the dialog with a message and runs nothing', async () => {
  const ctx = await mount();
  await openPanel(ctx);
  ctx.update({ results: [rows[1], rows[2]], selectedIndex: 0, phase: 'complete', statusMessage: '' });
  await waitFor(() => expect(dialog(ctx.view)).toBeNull());
  expect(ctx.view.getByText('Result is no longer available')).toBeTruthy();
  await fireEvent.keyDown(ctx.input, { key: 'Enter' });
  await flushRelay();
  expect(ctx.relayed()).toHaveLength(0);
  ctx.view.unmount();
});

it('a payload with a different record key for the same id closes the dialog (identity, not position)', async () => {
  const ctx = await mount();
  await openPanel(ctx);
  ctx.update({ results: [{ ...rows[0], recordKey: 'file:replaced' }, rows[1], rows[2]], selectedIndex: 0 });
  await waitFor(() => expect(dialog(ctx.view)).toBeNull());
  ctx.view.unmount();
});

it('a payload for a newer query sequence closes the dialog so a stale sequence is never sent', async () => {
  const ctx = await mount();
  await openPanel(ctx);
  ctx.update({ query: 'budget', sequence: 8, results: [rows[2], rows[0]], selectedIndex: 0 });
  await waitFor(() => expect(dialog(ctx.view)).toBeNull());
  await flushRelay();
  expect(ctx.relayed()).toHaveLength(0);
  ctx.view.unmount();
});

// ---- failure ----------------------------------------------------------------------------------

it('shows an error state when Rust cannot list actions and Escape still closes the dialog', async () => {
  const ctx = await mount({ actionsFor: () => Promise.reject(new Error('Result is no longer available')) });
  await ctx.ctrlK();
  const panel = await ctx.view.findByRole('dialog', { name: 'Result actions' });
  await waitFor(() => expect(within(panel).getByRole('status').textContent).toContain('Result is no longer available'));
  expect(within(panel).queryAllByRole('option')).toHaveLength(0);
  await fireEvent.keyDown(panel, { key: 'Escape' });
  await waitFor(() => expect(dialog(ctx.view)).toBeNull());
  ctx.view.unmount();
});

it('a slow action list shows a loading state and ignores Enter until it arrives', async () => {
  let release!: (actions: Action[]) => void;
  const ctx = await mount({ actionsFor: () => new Promise<Action[]>((resolve) => { release = resolve; }) });
  await ctx.ctrlK();
  const panel = await ctx.view.findByRole('dialog', { name: 'Result actions' });
  expect(panel.getAttribute('aria-busy')).toBe('true');
  await fireEvent.keyDown(filterBox(panel), { key: 'Enter' });
  await flushRelay();
  expect(ctx.relayed()).toHaveLength(0);
  release(FILE_ACTIONS);
  await within(panel).findAllByRole('option');
  expect(panel.getAttribute('aria-busy')).not.toBe('true');
  ctx.view.unmount();
});

it('closing before a slow list arrives discards it', async () => {
  let release!: (actions: Action[]) => void;
  const ctx = await mount({ actionsFor: () => new Promise<Action[]>((resolve) => { release = resolve; }) });
  await ctx.ctrlK();
  const panel = await ctx.view.findByRole('dialog', { name: 'Result actions' });
  await fireEvent.keyDown(filterBox(panel), { key: 'Escape' });
  await waitFor(() => expect(dialog(ctx.view)).toBeNull());
  release(FILE_ACTIONS);
  await flushRelay();
  expect(dialog(ctx.view)).toBeNull();
  ctx.view.unmount();
});
