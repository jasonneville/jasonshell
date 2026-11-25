import { listenHere } from '../ipc/subscriptions';
import { SHELL_SURFACES } from '../ipc/surfaces';
import { BACKDROP_CHANGED_EVENT, getBackdropStatus, type BackdropChangedEvent } from '../ipc/surfaceVisuals';
import { isBackdropEffect, setBackdropEffect } from './backdropPaint';

/** The windows native may put a system backdrop behind (`backdrop::policy::ELIGIBLE_LABELS`). */
const BACKDROP_SURFACES: ReadonlySet<string> = new Set([
  SHELL_SURFACES.searchPanel,
  SHELL_SURFACES.audioPanel,
  SHELL_SURFACES.calendarPanel,
  SHELL_SURFACES.trayPanel,
  SHELL_SURFACES.quickLaunchPanel,
  SHELL_SURFACES.speechHistoryPanel,
  SHELL_SURFACES.commandPanel,
  SHELL_SURFACES.settingsPanel,
  SHELL_SURFACES.processManager
]);

export function isBackdropSurface(surface: string): boolean {
  return BACKDROP_SURFACES.has(surface);
}

/** Follow native's backdrop for this window; returns the disposer. */
export function installBackdropSync(): () => void {
  let disposed = false;
  let told = false;
  let unlisten: (() => void) | undefined;

  async function follow() {
    try {
      const stop = await listenHere<BackdropChangedEvent | null>(BACKDROP_CHANGED_EVENT, ({ payload }) => {
        told = true;
        setBackdropEffect(payload?.active);
      });
      if (disposed) stop();
      else unlisten = stop;
    } catch (error) {
      console.error('JasonShell could not follow the panel backdrop', error);
    }
    if (disposed) return;
    // A change between the window's creation and the listener above reached nobody: read it once.
    // Without an answer the value native set at creation stands, and an event is always newer.
    const status = await getBackdropStatus().catch(() => null);
    if (!disposed && !told && isBackdropEffect(status?.active)) setBackdropEffect(status.active);
  }

  void follow();
  return () => {
    disposed = true;
    unlisten?.();
  };
}
