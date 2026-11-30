import { isTerminalFontZoomKey } from './terminalInput.js';
import {
  chordFromKeyboardEvent,
  terminalKeybindingForChord,
  type TerminalKeybindingId,
  type TerminalKeybindings
} from './terminalKeybindings.js';
import type { TerminalFocusDirection } from './terminalPaneTree';
import type { TerminalQuickSelectTarget } from './terminalQuickSelect';

export type TerminalPaneActionId = 'splitVertical' | 'splitHorizontal' | 'closePane';

const FOCUS_DIRECTIONS: Partial<Record<TerminalKeybindingId, TerminalFocusDirection>> = {
  focusPaneLeft: 'left',
  focusPaneRight: 'right',
  focusPaneUp: 'up',
  focusPaneDown: 'down'
};

const PANE_ACTIONS: Partial<Record<TerminalKeybindingId, TerminalPaneActionId>> = {
  splitRight: 'splitVertical',
  splitDown: 'splitHorizontal',
  closePane: 'closePane'
};

/** The panel operations a key press inside a pane can trigger. */
export interface TerminalKeyActions {
  readonly activePaneId: string;
  readonly quickSelectOpen: boolean;
  readonly searchOpen: boolean;
  quickSelectTargetForKey(key: string): TerminalQuickSelectTarget | undefined;
  closeQuickSelect(): void;
  openQuickSelectTarget(target: TerminalQuickSelectTarget): void;
  openSearch(): void;
  closeSearch(): void;
  zoomFont(delta: number): void;
  readonly keybindings: TerminalKeybindings;
  focusPaneInDirection(direction: TerminalFocusDirection): void;
  runPaneAction(id: TerminalPaneActionId): void;
  activatePane(paneId: string): void;
  copySelectedCommandOutput(): void;
  /** The autocomplete dropdown is showing for the active pane. */
  readonly suggestionsOpen: boolean;
  /** An option of the open dropdown is highlighted. */
  readonly suggestionHighlighted: boolean;
  moveSuggestion(delta: 1 | -1): void;
  /** `run`: submit it as if typed and Entered (keyboard highlight only); otherwise only fill the line in. */
  acceptHighlightedSuggestion(options?: { run?: boolean }): void;
  dismissSuggestions(): void;
}

/** What the handler needs from the pane that received the key. */
export interface TerminalKeyRuntime {
  readonly paneId: string;
  readonly currentInputSelectionActive: boolean;
  readonly terminal: { hasSelection(): boolean } | null;
  live(): boolean;
  deleteSelectedInput(): Promise<void>;
  copySelection(): Promise<void>;
  jumpToCommand(direction: -1 | 1): void;
  paste(): Promise<void>;
  /** The shell is about to edit the typed line in a way the tracker cannot follow (Tab completion). */
  markInputUnsynced?(): void;
}

/**
 * xterm custom key handler for every pane. Returns false when the panel consumed the key (xterm must
 * not send it to the shell), true when it should pass through.
 */
export function handleTerminalKey(
  actions: TerminalKeyActions,
  runtime: TerminalKeyRuntime,
  event: KeyboardEvent,
  onError: (context: string, error: unknown) => void = () => undefined
): boolean {
  if (!runtime.live()) return false;
  const down = event.type === 'keydown';
  const key = event.key.toLowerCase();
  const swallow = () => {
    event.preventDefault();
    event.stopPropagation();
  };
  const bound = down && !event.isComposing ? terminalKeybindingForChord(actions.keybindings, chordFromKeyboardEvent(event)) : null;
  const focusDirection = bound ? FOCUS_DIRECTIONS[bound] : undefined;
  if (focusDirection) { swallow(); actions.focusPaneInDirection(focusDirection); return false; }
  if (runtime.paneId !== actions.activePaneId) actions.activatePane(runtime.paneId);
  if (down && actions.quickSelectOpen) {
    if (event.key === 'Escape') { actions.closeQuickSelect(); return false; }
    const target = actions.quickSelectTargetForKey(key);
    if (target) actions.openQuickSelectTarget(target);
    return false;
  }
  // Autocomplete dropdown: only plain keys, and only these; everything else (typing included) reaches the shell.
  // preventDefault on keydown also stops the browser's follow-up keypress (Enter) from reaching xterm.
  if (down && actions.suggestionsOpen && !event.isComposing && !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey) {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      swallow();
      actions.moveSuggestion(event.key === 'ArrowDown' ? 1 : -1);
      return false;
    }
    if ((event.key === 'Enter' || event.key === 'Tab') && actions.suggestionHighlighted) {
      swallow();
      // Enter runs a keyboard-highlighted suggestion (the controller fills in a hovered one); Tab only fills in.
      actions.acceptHighlightedSuggestion({ run: event.key === 'Enter' });
      return false;
    }
    if (event.key === 'Escape') {
      swallow();
      actions.dismissSuggestions();
      return false;
    }
  }
  if (down && isTerminalFontZoomKey(event)) { swallow(); actions.zoomFont(event.key === '-' ? -1 : 1); return false; }
  if (down && event.ctrlKey && key === 'f') { actions.openSearch(); return false; }
  if (down && actions.searchOpen && event.key === 'Escape') { actions.closeSearch(); return false; }
  if (down && runtime.currentInputSelectionActive && (event.key === 'Backspace' || event.key === 'Delete')) {
    swallow();
    runtime.deleteSelectedInput().catch((error) => onError('Erasing the selected input failed', error));
    return false;
  }
  if (down && event.ctrlKey && key === 'c' && runtime.terminal?.hasSelection()) {
    swallow();
    runtime.copySelection().catch((error) => onError('Copying the selection failed', error));
    return false;
  }
  if (bound === 'previousCommand') { swallow(); runtime.jumpToCommand(-1); return false; }
  if (bound === 'nextCommand') { swallow(); runtime.jumpToCommand(1); return false; }
  const paneAction = bound ? PANE_ACTIONS[bound] : undefined;
  if (paneAction) {
    swallow();
    if (!event.repeat) actions.runPaneAction(paneAction);
    return false;
  }
  if (down && event.ctrlKey && event.shiftKey && key === 'c') { actions.copySelectedCommandOutput(); return false; }
  if (down && event.ctrlKey && key === 'v') {
    swallow();
    runtime.paste().catch((error) => onError('Pasting into the terminal failed', error));
    return false;
  }
  // Tab reaches the shell, which may complete the line: stop trusting the tracked text right away.
  if (down && event.key === 'Tab' && !event.isComposing) runtime.markInputUnsynced?.();
  return true;
}
