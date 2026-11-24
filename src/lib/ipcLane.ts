// Client half of the ordered-command contract (see src-tauri/src/ipc/lane.rs).
//
// Tauri runs async commands on a multi-thread runtime and extracts their arguments
// inside the spawned task, so two calls that are in flight at the same time can start
// in either order. Streams whose order matters (settings writes, pins, clipboard,
// audio device switches, speech capture/start/stop, task activation) therefore leave
// the webview one at a time per key: a call is only sent after the previous call of
// the same key settled. The native side keeps its own FIFO lane for callers that do
// not go through this helper.

const tails = new Map<string, Promise<unknown>>();

/** Runs `call` after every earlier call with the same key has settled (success or failure). */
export function serialInvoke<T>(key: string, call: () => Promise<T>): Promise<T> {
  const previous = tails.get(key);
  // Idle lane: start immediately and synchronously, exactly like an unchained call.
  const run: Promise<T> = previous ? previous.then(call, call) : call();
  const tail: Promise<unknown> = run.then(
    () => undefined,
    () => undefined
  );
  tails.set(key, tail);
  void tail.then(() => {
    if (tails.get(key) === tail) {
      tails.delete(key);
    }
  });
  return run;
}

interface LatestSlot<T> {
  running: boolean;
  pending?: { call: () => Promise<T>; waiters: Array<{ resolve: (value: T) => void; reject: (error: unknown) => void }> };
}

const latestSlots = new Map<string, LatestSlot<unknown>>();

/**
 * Latest-wins stream (sliders): while a call for `key` is in flight only the newest
 * follow-up is kept; every superseded caller receives the result of the call that
 * replaced it. The last value always reaches the native side last.
 */
export function latestInvoke<T>(key: string, call: () => Promise<T>): Promise<T> {
  let slot = latestSlots.get(key) as LatestSlot<T> | undefined;
  if (!slot) {
    slot = { running: false };
    latestSlots.set(key, slot as LatestSlot<unknown>);
  }
  const current = slot;
  if (!current.running) {
    current.running = true;
    const run = serialInvoke(`latest:${key}`, call);
    const finish = () => {
      current.running = false;
      const next = current.pending;
      current.pending = undefined;
      if (next) {
        latestInvoke(key, next.call).then(
          (value) => next.waiters.forEach((waiter) => waiter.resolve(value)),
          (error) => next.waiters.forEach((waiter) => waiter.reject(error))
        );
      } else if (latestSlots.get(key) === (current as LatestSlot<unknown>)) {
        latestSlots.delete(key);
      }
    };
    run.then(finish, finish);
    return run;
  }
  return new Promise<T>((resolve, reject) => {
    const waiters = current.pending?.waiters ?? [];
    waiters.push({ resolve, reject });
    current.pending = { call, waiters };
  });
}
