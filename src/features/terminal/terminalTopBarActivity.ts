import { EVENTS } from '../../ipc/events.js';
import { relayShellEvent } from '../../ipc/relay.js';
import { shouldAnimateTerminalCommand } from '../top-bar/topBarUxState';
import { reportTerminalError } from './terminalErrors';

export const TOP_BAR_TERMINAL_ACTIVITY_EVENT = EVENTS.terminalPanelActivity;

/**
 * Top-bar terminal button animation: starts when an important command is submitted, repeats on each
 * output while it runs, and ends (completed or not) at the shell end marker or when the session ends.
 * This module is the only place the panel notifies the top bar (relayed through Rust).
 */
export class TopBarTerminalActivity {
  private readonly important = new Set<string>();

  private emit(sessionId: string, active: boolean, completed = false): void {
    void relayShellEvent({ event: TOP_BAR_TERMINAL_ACTIVITY_EVENT, payload: { sessionId, active, completed } }).catch((error) =>
      reportTerminalError('Top bar terminal activity emit failed', error)
    );
  }

  commandSubmitted(sessionId: string | undefined, commandText: string): void {
    if (!sessionId || !shouldAnimateTerminalCommand(commandText)) return;
    this.important.add(sessionId);
    this.emit(sessionId, true);
  }

  output(sessionId: string | undefined): void {
    if (!sessionId || !this.important.has(sessionId)) return;
    this.emit(sessionId, true);
  }

  clear(sessionId: string | undefined, completed = false): void {
    if (!sessionId || !this.important.delete(sessionId)) return;
    this.emit(sessionId, false, completed);
  }

  /** The session is gone; forget it without telling the top bar. */
  forget(sessionId: string): void {
    this.important.delete(sessionId);
  }
}
