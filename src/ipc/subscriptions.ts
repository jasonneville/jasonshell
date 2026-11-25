import type { EventCallback, UnlistenFn } from '@tauri-apps/api/event';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';

/**
 * Listen for events addressed to this webview window only.
 *
 * Rust sends with `emit_to(<label>, …)`; a listener of kind `WebviewWindow` receives exactly
 * those. The global `listen()` from `@tauri-apps/api/event` defaults to target `Any` and also
 * receives events addressed to other windows, so production code must not use it.
 */
export function listenHere<T>(event: string, handler: EventCallback<T>): Promise<UnlistenFn> {
  return trackRegistration(getCurrentWebviewWindow().listen<T>(event, handler));
}

let inFlightRegistrations = 0;
let settledWaiters: Array<() => void> = [];

/** Counts a listener registration until it resolves or rejects; the promise is returned unchanged. */
/** Counts a window-level registration (`Window.listen`, `onFocusChanged`, ...) the same way `listenHere` does. */
export function trackListener<T>(registration: Promise<T>): Promise<T> {
  return trackRegistration(Promise.resolve(registration));
}

function trackRegistration<T>(registration: Promise<T>): Promise<T> {
  inFlightRegistrations += 1;
  const release = () => {
    inFlightRegistrations -= 1;
    if (inFlightRegistrations === 0) {
      const waiters = settledWaiters;
      settledWaiters = [];
      for (const resolve of waiters) resolve();
    }
  };
  registration.then(release, release);
  return registration;
}

/**
 * Resolves once every registration started through `listenHere` / `subscribeAll` so far has
 * settled (resolved or rejected). A lazy window reports `surface_ready` after this, because
 * native then sends it events its listeners must already be live to receive.
 */
export function whenListenersSettled(): Promise<void> {
  if (inFlightRegistrations === 0) return Promise.resolve();
  return new Promise((resolve) => settledWaiters.push(resolve));
}

export type ListenerRegistration = () => Promise<UnlistenFn>;

/**
 * Register several async listeners and return one synchronous disposer.
 *
 * A listener that resolves after disposal is released immediately. A failed registration is
 * reported through `onError` and does not prevent the others.
 */
export function subscribeAll(
  registrations: readonly ListenerRegistration[],
  onError: (error: unknown) => void = (error) => console.error('[jasonshell] listener registration failed', error)
): () => void {
  let disposed = false;
  const unlisteners: UnlistenFn[] = [];
  for (const register of registrations) {
    // Counted from this synchronous call, not from the microtask that starts the listener.
    trackRegistration(Promise.resolve().then(register))
      .then((unlisten) => {
        if (disposed) unlisten();
        else unlisteners.push(unlisten);
      })
      .catch(onError);
  }
  return () => {
    disposed = true;
    for (const unlisten of unlisteners.splice(0)) {
      try {
        unlisten();
      } catch (error) {
        onError(error);
      }
    }
  };
}
