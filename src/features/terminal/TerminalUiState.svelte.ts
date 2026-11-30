import type { TerminalQuickSelectTarget } from './terminalQuickSelect';

/** The header dropdowns; at most one is open at a time. */
export type TerminalHeaderMenu = 'session' | 'split' | 'recent' | 'cwd';

/** Transient UI state of the terminal panel: menus, search and Quick Select. */
export class TerminalUiState {
  contextMenu = $state.raw<{ x: number; y: number } | null>(null);
  headerMenu = $state<TerminalHeaderMenu | null>(null);
  /** Non-zero while a keyboard open asks the header menu to focus its first item; the menu resets it. */
  headerMenuFocusRequest = $state(0);
  searchOpen = $state(false);
  searchQuery = $state('');
  /** Incremented to ask the search input to take focus (it may already be open). */
  searchFocusRequest = $state(0);
  quickSelectOpen = $state(false);
  quickSelectTargets = $state.raw<TerminalQuickSelectTarget[]>([]);

  closeAll(): void {
    this.contextMenu = null;
    this.headerMenu = null;
    this.headerMenuFocusRequest = 0;
    this.quickSelectOpen = false;
    this.searchOpen = false;
  }

  openHeaderMenu(menu: TerminalHeaderMenu, focusFirst = false): void {
    this.contextMenu = null;
    this.headerMenu = menu;
    this.headerMenuFocusRequest = focusFirst ? this.headerMenuFocusRequest + 1 : 0;
  }

  toggleHeaderMenu(menu: TerminalHeaderMenu): void {
    if (this.headerMenu === menu) this.headerMenu = null;
    else this.openHeaderMenu(menu);
  }

  closeHeaderMenu(): void {
    this.headerMenu = null;
    this.headerMenuFocusRequest = 0;
  }

  openSearch(): void {
    this.searchOpen = true;
    this.searchFocusRequest += 1;
  }
}
