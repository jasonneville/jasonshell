// Tier 3 item 3 (R5, renderer half) RED component test: the centered panel size is committed to Rust (which owns it) only when the
// drag ends. The search-panel window has no `save_ui_state` grant, so persistence rides on `resize_search_panel { commit }`.
import { fireEvent, render, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import SearchPanelSurface from '../../src/components/SearchPanelSurface.svelte';
import { tauriMocks } from './setup';

type Size = { width: number; height: number; commit?: boolean };

beforeEach(() => {
  localStorage.clear();
  const tauri = tauriMocks();
  tauri.listen.mockResolvedValue(vi.fn());
  tauri.invoke.mockImplementation(async (command: string) => (command === 'get_search_panel_payload'
    ? { query: '', results: [], selectedIndex: -1, statusMessage: '', presentation: 'centered' } : null));
  for (const target of [HTMLElement.prototype as any]) {
    target.setPointerCapture = vi.fn();
    target.releasePointerCapture = vi.fn();
    target.hasPointerCapture = () => true;
  }
});
afterEach(() => { vi.restoreAllMocks(); });

const resizeCalls = () => tauriMocks().invoke.mock.calls
  .filter(([command]) => command === 'resize_search_panel')
  .map(([, args]) => (args as { request: Size }).request);

async function mountAndDrag(deltas: Array<[number, number]>) {
  const view = render(SearchPanelSurface);
  const grip = await view.findByRole('button', { name: 'Resize search panel' });
  await fireEvent.pointerDown(grip, { pointerId: 1, clientX: 100, clientY: 100 });
  for (const [x, y] of deltas) await fireEvent.pointerMove(grip, { pointerId: 1, clientX: 100 + x, clientY: 100 + y });
  return { view, grip };
}

it('intermediate drag moves resize the window without committing', async () => {
  const { view } = await mountAndDrag([[40, 20], [80, 40]]);
  await waitFor(() => expect(resizeCalls().length).toBeGreaterThanOrEqual(2));
  expect(resizeCalls().every((request) => !request.commit)).toBe(true);
  view.unmount();
});

it('pointer up commits the final clamped size exactly once', async () => {
  const { view, grip } = await mountAndDrag([[60, 30], [100, 50]]);
  await fireEvent.pointerUp(grip, { pointerId: 1, clientX: 200, clientY: 150 });
  await waitFor(() => expect(resizeCalls().some((request) => request.commit === true)).toBe(true));
  const commits = resizeCalls().filter((request) => request.commit === true);
  expect(commits).toHaveLength(1);
  expect(commits[0]).toEqual({ width: 820, height: 610, commit: true });
  view.unmount();
});

it('a cancelled drag also commits the size the user last saw so Rust and the window agree', async () => {
  const { view, grip } = await mountAndDrag([[30, 30]]);
  await fireEvent.pointerCancel(grip, { pointerId: 1, clientX: 130, clientY: 130 });
  await waitFor(() => expect(resizeCalls().filter((request) => request.commit === true)).toHaveLength(1));
  view.unmount();
});

it('a drag that never moves commits nothing', async () => {
  const { view, grip } = await mountAndDrag([]);
  await fireEvent.pointerUp(grip, { pointerId: 1, clientX: 100, clientY: 100 });
  await new Promise((resolve) => setTimeout(resolve, 20));
  expect(resizeCalls().filter((request) => request.commit === true)).toHaveLength(0);
  view.unmount();
});

it('sizes are clamped before they leave the renderer', async () => {
  const { view, grip } = await mountAndDrag([[5000, 5000]]);
  await fireEvent.pointerUp(grip, { pointerId: 1, clientX: 5100, clientY: 5100 });
  await waitFor(() => expect(resizeCalls().some((request) => request.commit === true)).toBe(true));
  expect(resizeCalls().at(-1)).toEqual({ width: 1200, height: 900, commit: true });
  view.unmount();
});

it('the panel never calls save_ui_state itself', async () => {
  const { view, grip } = await mountAndDrag([[60, 30]]);
  await fireEvent.pointerUp(grip, { pointerId: 1, clientX: 160, clientY: 130 });
  await new Promise((resolve) => setTimeout(resolve, 20));
  expect(tauriMocks().invoke.mock.calls.some(([command]) => command === 'save_ui_state' || command === 'migrate_ui_state_if_absent')).toBe(false);
  view.unmount();
});
