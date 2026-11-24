import type { TerminalQuickSelectTarget } from './terminalQuickSelect';

/** Transient UI state of the terminal panel: menus, search and Quick Select. */
export class TerminalUiState {
  contextMenu = $state.raw<{ x: number; y: number } | null>(null);
  actionMenuOpen = $state(false);
  recentMenuOpen = $state(false);
  searchOpen = $state(false);
  searchQuery = $state('');
  /** Incremented to ask the search input to take focus (it may already be open). */
  searchFocusRequest = $state(0);
  quickSelectOpen = $state(false);
  quickSelectTargets = $state.raw<TerminalQuickSelectTarget[]>([]);

  closeAll(): void {
    this.contextMenu = null;
    this.actionMenuOpen = false;
    this.recentMenuOpen = false;
    this.quickSelectOpen = false;
    this.searchOpen = false;
  }

  toggleActionMenu(): void {
    this.actionMenuOpen = !this.actionMenuOpen;
    this.recentMenuOpen = false;
  }

  toggleRecentMenu(): void {
    this.recentMenuOpen = !this.recentMenuOpen;
    this.actionMenuOpen = false;
  }

  openSearch(): void {
    this.searchOpen = true;
    this.searchFocusRequest += 1;
  }
}
