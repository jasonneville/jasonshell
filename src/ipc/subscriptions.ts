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
  return getCurrentWebviewWindow().listen<T>(event, handler);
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
    Promise.resolve()
      .then(register)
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
