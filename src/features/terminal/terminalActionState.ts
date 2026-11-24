import type { TerminalCommandRecord, TerminalCommandState } from '../stack-browser/terminalShellIntegration';
import type { TerminalActionState } from './terminalActions';
import type { TerminalPaneModel } from './terminalPaneTree';

export function selectedCommandRecord(state: TerminalCommandState | null | undefined, index: number): TerminalCommandRecord | null {
  const records = state?.records ?? [];
  if (!records.length) return null;
  const selectedIndex = index >= 0 ? index : records.length - 1;
  return records[Math.max(0, Math.min(records.length - 1, selectedIndex))] ?? null;
}

/** Never reads the xterm buffer: gating runs on every reactive update, so it only looks at marker numbers. */
export function commandRecordHasOutput(record: TerminalCommandRecord): boolean {
  return typeof record.outputStartMarker === 'number' || typeof record.endMarker === 'number';
}

export type TerminalActionStateInput = {
  activeSession: { cwd?: string } | null;
  hasTerminal: boolean;
  hasSelection: boolean;
  panes: readonly TerminalPaneModel[];
  backendSessionCount: number;
  commandState: TerminalCommandState | null;
  selectedCommandIndex: number;
  detectedTargetCount: number;
  sessionCreationInFlight: boolean;
};

export function buildTerminalActionState(input: TerminalActionStateInput): TerminalActionState {
  const record = selectedCommandRecord(input.commandState, input.selectedCommandIndex);
  const cwd = input.activeSession?.cwd || input.commandState?.cwd || record?.cwd || '';
  const hasVisiblePaneSession = input.panes.some((pane) => Boolean(pane.sessionId));
  const hasActiveSession = Boolean(input.activeSession || hasVisiblePaneSession || input.backendSessionCount > 0);
  return {
    hasTerminal: input.hasTerminal || hasActiveSession,
    hasSession: hasActiveSession,
    hasSelection: input.hasSelection,
    hasCommand: Boolean(record?.commandText),
    hasCommandOutput: Boolean(record && commandRecordHasOutput(record)),
    hasCwd: Boolean(cwd),
    hasDetectedTarget: input.detectedTargetCount > 0,
    hasRepo: Boolean(cwd),
    canCreateSession: !input.sessionCreationInFlight,
    canSplit: hasActiveSession,
    hasMultiplePanes: input.panes.length > 1
  };
}
