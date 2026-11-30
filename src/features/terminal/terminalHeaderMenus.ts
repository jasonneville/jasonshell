import type { TerminalHeaderMenu, TerminalUiState } from './TerminalUiState.svelte';

/** Hands focus back to a menu trigger when it is still on screen and usable. */
export function restoreTriggerFocus(trigger: HTMLElement | null | undefined): void {
  if (trigger?.isConnected && !(trigger as HTMLButtonElement).disabled) trigger.focus({ preventScroll: true });
}

/**
 * Keys on a header menu trigger. Escape closes only that menu (and only when it is open, so an idle
 * Escape still reaches the panel); ArrowDown opens it with focus on the first item.
 */
export function headerTriggerKeydown(event: KeyboardEvent, ui: TerminalUiState, menu: TerminalHeaderMenu): void {
  const trigger = event.currentTarget as HTMLButtonElement | null;
  if (event.key === 'Escape') {
    if (ui.headerMenu !== menu) return;
    event.preventDefault();
    event.stopPropagation();
    ui.closeHeaderMenu();
    restoreTriggerFocus(trigger);
  } else if (event.key === 'ArrowDown' && !trigger?.disabled) {
    event.preventDefault();
    ui.openHeaderMenu(menu, true);
  }
}
