// Tier 3 item 2: the renderer half of the lazy-window readiness handshake (RED until implemented).
//
// Contract for `src/App.svelte` (+ `src/ipc/subscriptions.ts`):
//  * Rust creates a lazy window with an initialization script that sets `globalThis.__JASONSHELL_SURFACE_INSTANCE__`
//    to a positive integer (the per-label instance id). Eager windows have no such global.
//  * After the surface component has been mounted AND every listener registration made through
//    `listenHere` / `subscribeAll` before that point has settled (resolved or rejected), App invokes
//    command `surface_ready` with args `{ instanceId }` exactly once. Rust treats it as "my open-event
//    listeners are live" and replays the pending open payload.
//  * No instance global (or an invalid one): never invoke it. Surface load failure: never invoke it (the
//    bounded Rust fallback covers a renderer that cannot become ready).
//  * A rejected listener registration must not block readiness (the fallback would otherwise delay every open).
import { render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { tauriMocks } from './setup';

const surface = vi.hoisted(() => ({ fail: false }));

vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({ label: 'audio-panel', listen: async () => () => {} })
}));
vi.mock('../../src/lib/surfaceLoader', () => ({
  loadSurfaceComponent: () =>
    surface.fail ? Promise.reject(new Error('chunk missing')) : import('./fixtures/listening-surface.svelte')
}));

import App from '../../src/App.svelte';

const INSTANCE_KEY = '__JASONSHELL_SURFACE_INSTANCE__';

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

function readyCalls() {
  return tauriMocks().invoke.mock.calls.filter(([command]) => command === 'surface_ready');
}

async function settle() {
  for (let i = 0; i < 20; i += 1) await Promise.resolve();
  await new Promise((resolve) => setTimeout(resolve, 20));
}

beforeEach(() => {
  surface.fail = false;
  vi.spyOn(console, 'error').mockImplementation(() => {});
  tauriMocks().invoke.mockImplementation(async () => undefined);
  tauriMocks().listen.mockImplementation(async () => () => {});
});
afterEach(() => {
  delete (globalThis as Record<string, unknown>)[INSTANCE_KEY];
});

describe('surface_ready handshake', () => {
  it('reports ready once, only after the surface listeners are registered', async () => {
    (globalThis as Record<string, unknown>)[INSTANCE_KEY] = 7;
    const open = deferred<() => void>();
    tauriMocks().listen.mockImplementation((event: string) =>
      event === 'lazy-fixture:open' ? open.promise : Promise.resolve(() => {})
    );
    render(App);
    await screen.findByRole('region', { name: 'Lazy surface fixture' });
    await settle();
    expect(readyCalls(), 'component mounted but a listener registration is still in flight').toHaveLength(0);

    open.resolve(() => {});
    await waitFor(() => expect(readyCalls()).toHaveLength(1));
    expect(readyCalls()[0][1]).toEqual({ instanceId: 7 });
    await settle();
    expect(readyCalls(), 'exactly once').toHaveLength(1);
  });

  it('still reports ready when a listener registration is rejected', async () => {
    (globalThis as Record<string, unknown>)[INSTANCE_KEY] = 12;
    tauriMocks().listen.mockImplementation((event: string) =>
      event === 'lazy-fixture:closed' ? Promise.reject(new Error('listen denied')) : Promise.resolve(() => {})
    );
    render(App);
    await waitFor(() => expect(readyCalls()).toHaveLength(1));
    expect(readyCalls()[0][1]).toEqual({ instanceId: 12 });
  });

  it('never reports ready for an eager window (no instance id)', async () => {
    render(App);
    await screen.findByRole('region', { name: 'Lazy surface fixture' });
    await settle();
    expect(readyCalls()).toHaveLength(0);
  });

  it.each([0, -3, 1.5, Number.NaN, '7', null])('ignores an invalid instance id (%s)', async (value) => {
    (globalThis as Record<string, unknown>)[INSTANCE_KEY] = value;
    render(App);
    await screen.findByRole('region', { name: 'Lazy surface fixture' });
    await settle();
    expect(readyCalls()).toHaveLength(0);
  });

  it('does not report ready when the surface component fails to load', async () => {
    (globalThis as Record<string, unknown>)[INSTANCE_KEY] = 9;
    surface.fail = true;
    render(App);
    await waitFor(() => expect(console.error).toHaveBeenCalled());
    await settle();
    expect(readyCalls()).toHaveLength(0);
  });
});
