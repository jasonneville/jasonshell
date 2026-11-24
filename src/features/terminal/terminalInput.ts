/**
 * Tracks the command line the user is typing, from the raw bytes xterm reports.
 *
 * Returns the new line text and every line submitted by Enter (non-blank only). Ctrl+C clears the
 * line without submitting. Control characters other than the ones above are ignored.
 */
export function reduceTerminalInput(text: string, data: string): { text: string; submitted: string[] } {
  const submitted: string[] = [];
  let current = text;
  for (const ch of data) {
    if (ch === '\r' || ch === '\n' || ch === '\u0003') {
      if ((ch === '\r' || ch === '\n') && current.trim()) submitted.push(current);
      current = '';
    } else if (ch === '\b' || ch === '\u007f') {
      current = current.slice(0, -1);
    } else if (!/^[\u0000-\u001f\u007f]$/.test(ch)) {
      current += ch;
    }
  }
  return { text: current, submitted };
}

export function quoteShellPath(path: string): string {
  return `'${path.replace(/'/g, "''")}'`;
}

export function cdCommandForDirectory(dir: string): string {
  return `cd ${quoteShellPath(dir)}`;
}

export function isTerminalFontZoomKey(event: Pick<KeyboardEvent, 'ctrlKey' | 'altKey' | 'metaKey' | 'shiftKey' | 'key'>): boolean {
  if (!event.ctrlKey || event.altKey || event.metaKey) return false;
  if (event.key === '-' && !event.shiftKey) return true;
  return event.key === '+' || event.key === '=';
}

export const TERMINAL_DEFAULT_FONT_SIZE = 13;
export const TERMINAL_MIN_FONT_SIZE = 9;
export const TERMINAL_MAX_FONT_SIZE = 28;

export function clampTerminalFontSize(value: number): number {
  return Math.min(TERMINAL_MAX_FONT_SIZE, Math.max(TERMINAL_MIN_FONT_SIZE, Math.round(value)));
}
