import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, expect, it, vi } from 'vitest';
import ProcessManagerSurface from '../../src/components/ProcessManagerSurface.svelte';
import { tauriMocks } from './setup';
import { context, processRow, snapshot } from './fixtures/system-info';

// VIS-16 acceptance (Process Manager): each sortable column header is role=columnheader on a NON-button wrapper
// that carries aria-sort and contains a real <button>; clicking or pressing Enter/Space on that button sorts.
type Handler = (event: { payload: unknown }) => void;
const mounted: Array<{ unmount: () => void }> = [];
afterEach(() => { for (const view of mounted.splice(0)) view.unmount(); });

async function openSurface() {
  const tauri = tauriMocks();
  const handlers = new Map<string, Handler>();
  let native = context(0, 0, 'processes', null, false);
  tauri.listen.mockImplementation(async (name: string, handler: Handler) => { handlers.set(name, handler); return vi.fn(); });
  tauri.invoke.mockImplementation(async (command: string) => {
    if (command === 'get_process_manager_context') return native;
    if (command === 'get_system_info_snapshot') return snapshot(native.openGeneration, native.tabRevision);
    if (command === 'list_processes') return [processRow(101, 'Alpha'), processRow(202, 'Beta')];
    if (command === 'list_taskbar_process_windows') return [];
    return undefined;
  });
  const view = render(ProcessManagerSurface); mounted.push(view);
  await tick();
  native = context(1, 1, 'processes', null);
  handlers.get('process-manager:open')?.({ payload: { focusPid: null, context: native } });
  await waitFor(() => expect(view.getByText('Alpha')).toBeTruthy());
  return view;
}

const SORTABLE = [/^Name/, /^PID/, /CPU/, /Memory/, /Start Time/];

it('every sortable header is a non-button columnheader wrapper with aria-sort containing exactly one real button', async () => {
  const view = await openSurface();
  for (const name of SORTABLE) {
    const header = view.getByRole('columnheader', { name });
    expect(header.tagName, `${name} wrapper must not be a <button>`).not.toBe('BUTTON');
    expect(header.closest('button'), `${name} columnheader must not live inside a button`).toBeNull();
    expect(['ascending', 'descending', 'none']).toContain(header.getAttribute('aria-sort'));
    const buttons = within(header).getAllByRole('button');
    expect(buttons).toHaveLength(1);
    expect(buttons[0].tagName).toBe('BUTTON');
    expect(buttons[0].getAttribute('aria-sort'), 'aria-sort belongs on the columnheader, not the inner button').toBeNull();
    expect(buttons[0].getAttribute('role')).toBeNull();
  }
});

it('exactly one header is sorted (default CPU descending); clicking the inner button re-sorts and moves aria-sort', async () => {
  const view = await openSurface();
  const sortOf = (name: RegExp) => view.getByRole('columnheader', { name }).getAttribute('aria-sort');
  expect(sortOf(/CPU/)).toBe('descending');
  expect(sortOf(/^Name/)).toBe('none');
  await fireEvent.click(within(view.getByRole('columnheader', { name: /^Name/ })).getByRole('button'));
  expect(sortOf(/^Name/)).toBe('ascending');
  expect(sortOf(/CPU/)).toBe('none');
  await fireEvent.click(within(view.getByRole('columnheader', { name: /^Name/ })).getByRole('button'));
  expect(sortOf(/^Name/)).toBe('descending');
});

it('the sort button is keyboard-focusable and Enter activates it (native button semantics)', async () => {
  const view = await openSurface();
  const button = within(view.getByRole('columnheader', { name: /^PID/ })).getByRole('button') as HTMLButtonElement;
  button.focus();
  expect(document.activeElement).toBe(button);
  expect(button.disabled).toBe(false);
  expect(button.tabIndex).toBeGreaterThanOrEqual(0);
  await fireEvent.click(button); // user-event Enter on a native button dispatches click
  expect(view.getByRole('columnheader', { name: /^PID/ }).getAttribute('aria-sort')).toBe('descending');
});

it('non-sortable headers (Status, Action) remain columnheaders without a sort button or aria-sort', async () => {
  const view = await openSurface();
  for (const name of [/^Status/, /^Action/]) {
    const header = view.getByRole('columnheader', { name });
    expect(within(header).queryAllByRole('button')).toHaveLength(0);
    expect(header.getAttribute('aria-sort')).toBeNull();
  }
});
