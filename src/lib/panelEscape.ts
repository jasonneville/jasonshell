/**
 * Shared Escape rule of every transient flyout (DISMISS-05).
 *  - Only a plain Escape is handled; an Escape an inner layer (menu, picker) already consumed is left alone.
 *  - A held key (`repeat`) is swallowed and never closes, so a stray repeat cannot hit a freshly opened panel.
 *  - Otherwise the default action is prevented and `close` runs once.
 * Returns whether the event was handled here.
 */
export function handlePanelEscape(
  event: KeyboardEvent,
  close: () => unknown
): boolean {
  if (event.key !== 'Escape' || event.defaultPrevented) return false;
  event.preventDefault();
  if (event.repeat) return true;
  try {
    const result = close();
    if (result instanceof Promise) result.catch((error) => console.error('Panel Escape close failed', error));
  } catch (error) {
    console.error('Panel Escape close failed', error);
  }
  return true;
}
