import type { TerminalCommandState } from '../stack-browser/terminalShellIntegration';
import { buildTerminalTabTitle } from './terminalTabTitle';

/** What a tab or pane title is derived from while a session has (or had) a runtime. */
export type TerminalTitleInputs = {
  cwd?: string;
  currentInputText?: string;
  commandState?: TerminalCommandState | null;
};

export function isDefaultTerminalProfileTitle(title: string): boolean {
  return /^(Terminal|Windows Terminal|PowerShell|Git Bash)$/i.test(title.trim());
}

/**
 * A title the user chose, or a custom one reported by the backend. The stock profile names are not
 * manual: for those the working directory or running command is a better label.
 */
export function manualTerminalTitle(renamed: boolean, title?: string): string | undefined {
  if (!title) return undefined;
  if (renamed) return title;
  return isDefaultTerminalProfileTitle(title) ? undefined : title;
}

export function terminalTitleFor(args: {
  profileTitle?: string;
  renamed: boolean;
  sessionCwd?: string;
  inputs?: TerminalTitleInputs | null;
}): string {
  return buildTerminalTabTitle({
    profileTitle: args.profileTitle,
    manualTitle: manualTerminalTitle(args.renamed, args.profileTitle),
    cwd: args.inputs?.cwd || args.sessionCwd,
    currentInputText: args.inputs?.currentInputText,
    commandState: args.inputs?.commandState ?? null
  });
}
