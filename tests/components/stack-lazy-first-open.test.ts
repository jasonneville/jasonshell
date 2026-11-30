// Tier 3 item 2: the stack popup is a lazy window. Rust sends its first open event right after the
// surface reports `surface_ready`, which App.svelte sends once every tracked listener registration has
// settled. The real surface must therefore have its open listener (and the rest of its batch) live by
// then, and that first open must be handled with no focus event and no extra pull to rescue it.
import { render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { tick } from 'svelte';
import { root, other, resetBridge, ledger, handlers, emit, overrides } from '../browser/stack-external-refresh/bridge';
vi.mock('@tauri-apps/api/core', async () => import('../browser/stack-external-refresh/bridge'));
vi.mock('@tauri-apps/api/event', async () => import('../browser/stack-external-refresh/bridge'));
vi.mock('@tauri-apps/api/window', async () => import('../browser/stack-external-refresh/bridge'));
import StackPopupSurface from '../../src/components/StackPopupSurface.svelte';
import { whenListenersSettled } from '../../src/ipc/subscriptions';

const OPEN = 'stack-popup:open';
const CLOSE_REQUESTED = 'stack-popup:close-requested';
const shownPath = () => document.querySelector('.stack-path')?.getAttribute('title');
const count = (event: string) => handlers.get(event)?.size ?? 0;

beforeEach(() => {
  resetBridge();
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} });
});
afterEach(() => vi.unstubAllGlobals());

it('has its open and close listeners live when the listener batch settles, before the first open event', async () => {
  render(StackPopupSurface);
  await tick();
  await whenListenersSettled();
  expect(count(OPEN), 'open listener registered inside the tracked batch').toBe(1);
  expect(count(CLOSE_REQUESTED)).toBe(1);
  expect(count('tauri://destroyed'), 'window-level registrations are tracked too').toBeGreaterThan(0);
});

it('handles the first open event that arrives right after readiness with no focus event', async () => {
  render(StackPopupSurface);
  await tick();
  await whenListenersSettled();
  await emit(OPEN, { path: other, requestId: 'first-open' });
  await waitFor(() => expect(shownPath()).toBe(other));

  expect(ledger.filter((entry) => entry.command === 'read_stack_folder' && entry.args.path === other)).toHaveLength(1);
  await screen.findByText('draft.txt');
});

it('shows the pulled latest request when the open event was sent before the listener existed', async () => {
  render(StackPopupSurface);
  await waitFor(() => expect(shownPath()).toBe(root));
  expect(ledger.filter((entry) => entry.command === 'get_stack_popup_request')).toHaveLength(1);
});

// Prewarm: the window is built hidden with no open request. Mounting it must stay cheap: one pull, no folder
// listing, no git status and no watch until a real open arrives.
it('does no folder, git or watch work when it mounts without any open request (idle prewarm)', async () => {
  overrides.set('get_stack_popup_request', () => null);
  render(StackPopupSurface);
  await tick();
  await whenListenersSettled();
  await new Promise((resolve) => setTimeout(resolve, 50));
  const heavy = ledger.filter((entry) => /^(read_stack_folder|get_stack_git_|start_stack_folder_watch)/.test(entry.command));
  expect(heavy.map((entry) => entry.command)).toEqual([]);
  expect(count(OPEN), 'still listening for the real open').toBe(1);
});
