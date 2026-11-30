import { cdCommandForDirectory } from './terminalInput.js';

export type TerminalSuggestionKind = 'history' | 'command' | 'directory';

export interface TerminalSuggestion {
  text: string;
  kind: TerminalSuggestionKind;
}

export interface TerminalSuggestionContext {
  /** Current typed line. */
  input: string;
  /** This session's submitted commands, newest first. */
  sessionHistory: string[];
  /** Shell history file entries, newest first (may be empty). */
  persistedHistory: string[];
  /** Recently visited directories, newest first. */
  recentDirectories: string[];
  limit?: number;
}

export const DEFAULT_SUGGESTION_LIMIT = 8;

const TOP_LEVEL_COMMANDS = [
  'git', 'npm', 'cd', 'ls', 'dir', 'cls', 'clear', 'code .', 'Get-ChildItem', 'Set-Location', 'Get-Process',
  'Remove-Item', 'Copy-Item', 'Move-Item', 'New-Item', 'cargo', 'node', 'python', 'winget'
];

const GIT_SUBCOMMANDS = [
  'status', 'add', 'commit', 'checkout', 'switch', 'pull', 'push', 'log', 'diff', 'branch', 'stash', 'restore', 'fetch',
  'merge', 'rebase'
];

const PACKAGE_MANAGER_SUBCOMMANDS = ['install', 'run', 'test', 'run dev', 'run build'];

const SUBCOMMAND_CATALOG: Record<string, string[]> = {
  git: GIT_SUBCOMMANDS,
  npm: PACKAGE_MANAGER_SUBCOMMANDS,
  pnpm: PACKAGE_MANAGER_SUBCOMMANDS
};

/** Index of the next suggestion highlight: -1 means none; wraps at both ends. */
export function stepSuggestionIndex(current: number, delta: 1 | -1, count: number): number {
  if (count <= 0) return -1;
  if (current < 0 || current >= count) return delta === 1 ? 0 : count - 1;
  return (current + delta + count) % count;
}

export function buildTerminalSuggestions(ctx: TerminalSuggestionContext): TerminalSuggestion[] {
  const typed = ctx.input.trim();
  if (!typed) return [];
  const limit = Math.max(0, ctx.limit ?? DEFAULT_SUGGESTION_LIMIT);
  const lead = ctx.input.trimStart();
  const leadLower = lead.toLowerCase();
  const typedLower = typed.toLowerCase();

  const seen = new Set<string>();
  const out: TerminalSuggestion[] = [];
  const push = (text: string, kind: TerminalSuggestionKind) => {
    if (!text || text.trim() === typed || seen.has(text)) return;
    seen.add(text);
    out.push({ text, kind });
  };

  const history = [...ctx.sessionHistory, ...ctx.persistedHistory];
  for (const entry of history) {
    if (entry.toLowerCase().startsWith(leadLower)) push(entry, 'history');
  }
  for (const suggestion of catalogSuggestions(lead, ctx.recentDirectories)) push(suggestion.text, suggestion.kind);
  for (const entry of history) {
    if (entry.toLowerCase().includes(typedLower)) push(entry, 'history');
  }
  return out.slice(0, limit);
}

function catalogSuggestions(lead: string, recentDirectories: string[]): TerminalSuggestion[] {
  const match = /^(\S+)(\s+)([\s\S]*)$/.exec(lead);
  if (!match) {
    const lower = lead.toLowerCase();
    return TOP_LEVEL_COMMANDS.filter((cmd) => cmd.toLowerCase().startsWith(lower)).map((text) => ({ text, kind: 'command' }));
  }
  const [, first, gap, rest] = match;
  const prefix = `${first}${gap}`;
  const restLower = rest.toLowerCase();
  const firstLower = first.toLowerCase();
  if (firstLower === 'cd') {
    const dirs = recentDirectories
      .filter((dir) => dir.toLowerCase().includes(restLower.replace(/^['"]/, '')))
      .map((dir): TerminalSuggestion => ({ text: cdCommandForDirectory(dir), kind: 'directory' }));
    const up: TerminalSuggestion[] = '..'.startsWith(restLower) ? [{ text: `${prefix}..`, kind: 'command' }] : [];
    return [...up, ...dirs];
  }
  const subs = SUBCOMMAND_CATALOG[firstLower];
  if (!subs) return [];
  return subs.filter((sub) => sub.startsWith(restLower)).map((sub) => ({ text: `${prefix}${sub}`, kind: 'command' }));
}
