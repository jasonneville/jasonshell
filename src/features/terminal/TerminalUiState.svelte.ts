import type { TerminalQuickSelectTarget } from './terminalQuickSelect';

/** The header dropdowns; at most one is open at a time. */
export type TerminalHeaderMenu = 'session' | 'split' | 'recent' | 'cwd';

/** Transient UI state of the terminal panel: menus, search, Quick Select and the autocomplete dropdown. */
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

  /** Runtime whose typed line drives the autocomplete dropdown (the pane the user last typed in). */
  suggestionOwner = $state<string | null>(null);
  /** That runtime's typed line, mirrored here so the dropdown recomputes as it changes. */
  suggestionInput = $state('');
  /** False while the shell may have changed the line behind the tracker's back (see `inputSynced`). */
  suggestionInputSynced = $state(true);
  /** Highlighted option, -1 for none (a plain Enter then still runs the typed line). */
  suggestionIndex = $state(-1);
  /** What set the highlight: Enter runs only a keyboard highlight (a hovered row is only filled in). */
  suggestionHighlightSource = $state<'keyboard' | 'pointer' | null>(null);
  /** Escape (or an accept) hides the dropdown until the typed line changes. */
  suggestionsDismissed = $state(false);

  closeAll(): void {
    this.contextMenu = null;
    this.headerMenu = null;
    this.headerMenuFocusRequest = 0;
    this.quickSelectOpen = false;
    this.searchOpen = false;
    this.dismissSuggestions();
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
    this.dismissSuggestions();
  }

  /** Records a typed-line change; a different line (or pane) clears the highlight and any dismissal. */
  trackSuggestionInput(runtimeId: string, text: string, synced = true): void {
    this.suggestionInputSynced = synced;
    if (runtimeId !== this.suggestionOwner || text !== this.suggestionInput) {
      this.suggestionsDismissed = false;
      this.suggestionIndex = -1;
      this.suggestionHighlightSource = null;
    }
    this.suggestionOwner = runtimeId;
    this.suggestionInput = text;
  }

  dismissSuggestions(): void {
    this.suggestionsDismissed = true;
    this.suggestionIndex = -1;
    this.suggestionHighlightSource = null;
  }
}
