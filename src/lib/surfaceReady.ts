import { IPC_COMMANDS } from '../ipc/commands.js';
import { invoke } from '../ipc/invoke.js';
import { whenListenersSettled } from '../ipc/subscriptions';

/**
 * Rust creates a lazy window with an initialization script that sets this global to the
 * window's positive integer instance id. Eager windows have no such global.
 */
export const SURFACE_INSTANCE_KEY = '__JASONSHELL_SURFACE_INSTANCE__';

export function readSurfaceInstance(): number | null {
  const value = (globalThis as Record<string, unknown>)[SURFACE_INSTANCE_KEY];
  return typeof value === 'number' && Number.isSafeInteger(value) && value > 0 ? value : null;
}

/**
 * Tells Rust this lazy window's surface is mounted and its event listeners are live, so the
 * pending open (and the reveal of the window) can proceed. Waits for every listener
 * registration made so far; a rejected registration does not hold it back, because Rust's
 * bounded fallback would otherwise delay every open.
 */
export async function reportSurfaceReady(instanceId: number): Promise<void> {
  await whenListenersSettled();
  await invoke(IPC_COMMANDS.surfaceReady, { instanceId });
}
