import { invoke } from '../ipc/invoke.js';
import { IPC_COMMANDS } from '../ipc/commands.js';

/** The launcher panels whose lazy window a button may build ahead of its click. */
export type PrewarmablePanel = 'audio' | 'calendar' | 'tray' | 'quickLaunch';

const inFlight = new Set<PrewarmablePanel>();

/**
 * Asks Rust to build `panel`'s hidden window, so a click right after finds it ready. Fire-and-forget:
 * never opens anything, one request per panel at a time, and a failure is only a missed warm-up.
 */
export function prewarmPanel(panel: PrewarmablePanel): void {
  if (inFlight.has(panel)) return;
  inFlight.add(panel);
  const settle = () => void inFlight.delete(panel);
  try {
    Promise.resolve(invoke(IPC_COMMANDS.prewarmPanel, { panel })).then(settle, (error: unknown) => {
      settle();
      console.debug('Panel prewarm failed', panel, error);
    });
  } catch (error) {
    settle();
    console.debug('Panel prewarm failed', panel, error);
  }
}
