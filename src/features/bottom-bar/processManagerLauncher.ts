import { showProcessManager } from '../../lib/processManager';

/** Opens (or toggles) the Process Manager anchored under the bar button. */
export async function openProcessManager(
  target: EventTarget | null,
  hidePreview: () => Promise<void>,
  focusPid: number | null = null
) {
  const button = target instanceof HTMLElement ? target : null;
  if (!button) return;
  await hidePreview();
  const rect = button.getBoundingClientRect();
  try {
    await showProcessManager({ anchorLeft: rect.left, anchorWidth: rect.width, focusPid, toggle: focusPid === null });
  } catch (error) {
    console.error('Failed to open process manager', error);
  }
}

/** Pointer press activates immediately so a cancelled long press still toggles the manager. */
export function processManagerPointerDown(open: (target: EventTarget | null) => void) {
  return (event: PointerEvent) => {
    if (event.button !== 0 || !event.isPrimary) return;
    event.preventDefault();
    event.stopPropagation();
    open(event.currentTarget);
  };
}

/** Keyboard and assistive clicks have detail 0 and stay independent of pointer cancel. */
export function processManagerClick(open: (target: EventTarget | null) => void) {
  return (event: MouseEvent) => {
    if (event.detail === 0) open(event.currentTarget);
  };
}
