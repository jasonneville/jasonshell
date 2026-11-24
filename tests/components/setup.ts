import { afterEach, beforeEach, vi } from 'vitest';
import { cleanup, configure } from '@testing-library/svelte';

// Slow (shared Windows) runners: findBy*/waitFor poll up to 4s instead of 1s. Passing tests are not slower; only
// condition waits that would otherwise flake on CPU contention get more time (TST-14).
configure({ asyncUtilTimeout: 4000 });

const tauri = vi.hoisted(() => ({
  listen: vi.fn(),
  emitTo: vi.fn(),
  invoke: vi.fn()
}));
export function tauriMocks() { return tauri; }

vi.mock('@tauri-apps/api/event', () => ({ listen: tauri.listen, emitTo: tauri.emitTo, emit: vi.fn() }));
vi.mock('@tauri-apps/api/core', async () => {
  const { relayAwareInvoke } = await import('../support/relayBridge');
  return { invoke: relayAwareInvoke(tauri.invoke, (target, event, payload) => tauri.emitTo(target, event, payload)), Channel: class { onmessage = (_: unknown) => {}; } };
});
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ listen: tauri.listen, label: 'test-window' }) }));
// `listenHere` (src/ipc/subscriptions.ts) registers through the current webview window. The real
// WebviewWindow.listen is a window-scoped `event.listen`, so delegate to whatever `listen` the test
// file mocked for '@tauri-apps/api/event' (this setup's spy unless the file replaces it).
vi.mock('@tauri-apps/api/webviewWindow', async () => {
  const event = await import('@tauri-apps/api/event');
  return {
    getCurrentWebviewWindow: () => ({
      label: 'test-window',
      listen: (name: string, handler: (event: unknown) => void, options?: unknown) => (event.listen as (...args: unknown[]) => Promise<() => void>)(name, handler, options)
    })
  };
});

// jsdom has no layout observer or media-query evaluator. Surface tests that
// need changing geometry/preferences override these controlled inert defaults.
beforeEach(() => {
  vi.stubGlobal('ResizeObserver', class {
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  vi.stubGlobal('matchMedia', (media: string) => Object.assign(new EventTarget(), {
    matches: false, media, onchange: null,
    addListener() {}, removeListener() {},
    dispatchEvent: EventTarget.prototype.dispatchEvent
  }));
});

afterEach(() => {
  cleanup(); vi.useRealTimers(); vi.unstubAllGlobals();
  tauri.listen.mockReset(); tauri.emitTo.mockReset(); tauri.invoke.mockReset();
});
