import { createContext } from 'svelte';

export type MenuCloseReason = 'escape' | 'outside' | 'tab' | 'select' | 'back';
export interface MenuContext {
  /** Managed menus rove focus; manual ones leave tab order to the caller. */
  readonly managed: boolean;
  close(reason: MenuCloseReason): void;
}

const [getContext, setContext] = createContext<MenuContext>();
export const setMenuContext = setContext;
export function getMenuContext(): MenuContext | undefined {
  try {
    return getContext();
  } catch {
    return undefined;
  }
}

/** Enabled items that belong to this menu, not to a nested submenu. */
export function menuItems(menu: HTMLElement): HTMLElement[] {
  return [...menu.querySelectorAll<HTMLElement>('[role^="menuitem"]')].filter((item) =>
    item.closest('[role="menu"]') === menu
    && !(item as HTMLButtonElement).disabled
    && item.getAttribute('aria-disabled') !== 'true');
}

export class Typeahead {
  #buffer = '';
  #timer: ReturnType<typeof setTimeout> | undefined;

  get active() {
    return this.#buffer !== '';
  }

  next(items: readonly HTMLElement[], current: number, key: string): number {
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => { this.#buffer = ''; }, 500);
    this.#buffer += key.toLowerCase();
    // Repeating one letter cycles through its matches.
    const cycle = [...this.#buffer].every((character) => character === this.#buffer[0]);
    const needle = cycle ? this.#buffer[0] : this.#buffer;
    const from = cycle ? current + 1 : Math.max(0, current);
    for (let step = 0; step < items.length; step++) {
      const index = (from + step) % items.length;
      const label = items[index].querySelector('.js-menu__label') ?? items[index];
      const text = (items[index].getAttribute('aria-label') ?? label.textContent ?? '').trim().toLowerCase();
      if (text.startsWith(needle)) return index;
    }
    return -1;
  }

  reset() {
    clearTimeout(this.#timer);
    this.#buffer = '';
  }
}
