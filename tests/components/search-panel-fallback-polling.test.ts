// Search audit FE-05 (Lane D): the panel's get_search_panel_payload fallback poll. Fake setTimeout (no waitFor); mocked IPC.
// Contract: polling stops once a live search-panel:update for the current open arrived; an unchanged payload (same sequence,
// phase and signature) is not re-applied; a poll never steals focus (only the open does); a changed payload still applies.
import { fireEvent, render } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import SearchPanelSurface from '../../src/components/SearchPanelSurface.svelte';
import type { SearchPanelPayload, SearchPanelResult } from '../../src/lib/searchPanel';
import { tauriMocks } from './setup';

type Handler = (event: { payload: unknown }) => void;
const row = (id: string, kind = 'file', title = id) => ({ id, kind, providerId: kind === 'clipboard' ? 'clipboard' : 'everything', title, subtitle: '', terms: '', priority: 0, recordKey: id }) as SearchPanelResult;
const payload = (over: Partial<SearchPanelPayload> = {}): SearchPanelPayload =>
  ({ query: 'clip x', results: [row('file:a', 'file', 'report.docx')], selectedIndex: 0, statusMessage: '', presentation: 'centered', phase: 'complete', sequence: 9, ...over });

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
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
});
afterEach(() => {
  vi.useRealTimers();
  for (const [name, descriptor] of popoverDescriptors) {
    if (descriptor) Object.defineProperty(HTMLElement.prototype, name, descriptor);
    else Reflect.deleteProperty(HTMLElement.prototype, name);
  }
});

const settle = (ms: number) => vi.advanceTimersByTimeAsync(ms);

async function mount(poll: () => SearchPanelPayload | null) {
  const tauri = tauriMocks();
  const handlers = new Map<string, Handler>();
  tauri.listen.mockImplementation(async (name: string, callback: Handler) => { handlers.set(name, callback); return vi.fn(); });
  tauri.invoke.mockImplementation(async (command: string) => (command === 'get_search_panel_payload' ? poll() : null));
  const view = render(SearchPanelSurface);
  await settle(0);
  const polls = () => tauri.invoke.mock.calls.filter((args) => args[0] === 'get_search_panel_payload').length;
  const titles = () => [...view.container.querySelectorAll('[role="option"] strong')].map((node) => node.textContent);
  const input = () => view.getByRole('combobox', { name: 'Search Everything' }) as HTMLInputElement;
  return { view, polls, titles, input, deliver: (body: unknown) => handlers.get('search-panel:update')!({ payload: body }) };
}

it('FE-05: polling stops after a live update for the current open arrived (no endless 2 s poll while results show)', async () => {
  const ctx = await mount(() => null);
  await settle(1_000);
  expect(ctx.polls(), 'the fallback poll runs while no live event has arrived').toBeGreaterThan(0);
  ctx.deliver(payload());
  await settle(0);
  const before = ctx.polls();
  await settle(60_000);
  expect(ctx.polls(), 'no get_search_panel_payload after the live event').toBe(before);
  expect(ctx.titles()).toEqual(['report.docx']);
  ctx.view.unmount();
});

it('FE-05: an unchanged polled payload (same sequence, phase, signature) is not re-applied', async () => {
  const clip = payload({ results: [row('clipboard:c-1', 'clipboard', 'hunter2 preview text'), row('file:a', 'file', 'report.docx')] });
  const ctx = await mount(() => clip);
  expect(ctx.titles()).toContain('hunter2 preview text');
  await fireEvent.blur(window); // the shell hides the panel: clipboard previews must not stay in memory
  await settle(0);
  expect(ctx.titles()).not.toContain('hunter2 preview text');
  await settle(10_000);
  expect(ctx.titles(), 'a re-applied identical payload would repaint the purged clipboard rows').not.toContain('hunter2 preview text');
  ctx.view.unmount();
});

it('FE-05: a changed polled payload (new sequence) still applies', async () => {
  let current = payload();
  const ctx = await mount(() => current);
  expect(ctx.titles()).toEqual(['report.docx']);
  current = payload({ sequence: 10, results: [row('file:b', 'file', 'budget.xlsx')] });
  await settle(10_000);
  expect(ctx.titles()).toEqual(['budget.xlsx']);
  ctx.view.unmount();
});

it('FE-05: a poll never calls focusQueryInput after the open (blurred input stays blurred), the open still focuses it', async () => {
  const ctx = await mount(() => payload());
  expect(document.activeElement, 'the open focuses the centered query input').toBe(ctx.input());
  ctx.input().blur();
  expect(document.activeElement).not.toBe(ctx.input());
  await settle(10_000);
  expect(document.activeElement, 'polling must not steal focus').not.toBe(ctx.input());
  ctx.view.unmount();
});

it('review 3: polling is re-armed per open - after a hide and a re-show with no live event the poll resumes, applies, and focuses again', async () => {
  let current = payload();
  const ctx = await mount(() => current);
  // Open #1 gets a live update: polling stops.
  ctx.deliver(payload({ sequence: 10, results: [row('file:live', 'file', 'live.txt')] }));
  await settle(0);
  expect(ctx.titles()).toEqual(['live.txt']);
  const afterLive = ctx.polls();
  await settle(5_000);
  expect(ctx.polls(), 'stopped after the live event').toBe(afterLive);
  // Hide (the shell hides on blur), then show again: the panel is shown by the shell, no live event follows.
  ctx.input().blur();
  await fireEvent.blur(window);
  current = payload({ sequence: 12, results: [row('file:open2', 'file', 'second-open.txt')] });
  Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => 'visible' });
  document.dispatchEvent(new Event('visibilitychange'));
  await fireEvent.focus(window);
  await settle(10_000);
  expect(ctx.polls(), 'the fallback poll resumed for open #2').toBeGreaterThan(afterLive);
  expect(ctx.titles(), 'the polled payload applied on open #2').toEqual(['second-open.txt']);
  expect(document.activeElement, 'the first payload of open #2 focuses the input again').toBe(ctx.input());
  ctx.view.unmount();
});
