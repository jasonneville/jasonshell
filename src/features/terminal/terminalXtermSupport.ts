import type { ITerminalOptions } from '@xterm/xterm';
import { addShellPreferencesChangeListener, getInitialShellPreferences } from '../../lib/shellPreferences';
import { activeTerminalTheme, TERMINAL_MINIMUM_CONTRAST_RATIO } from '../../lib/terminalTheme';
import type { TerminalCommandRecord } from '../stack-browser/terminalShellIntegration';
import { terminalFontFamily } from './terminalFont';

/** Shared xterm options of every pane: DOM renderer, ConPTY semantics, theme from the active shell theme. */
export function terminalOptions(
  fontSize: number,
  screenReaderMode: boolean = getInitialShellPreferences().terminalScreenReaderMode
): ITerminalOptions {
  return {
    allowProposedApi: false,
    convertEol: false,
    cursorBlink: true,
    fontFamily: terminalFontFamily(),
    fontSize,
    lineHeight: 1.25,
    scrollback: 8000,
    letterSpacing: 0,
    screenReaderMode,
    minimumContrastRatio: TERMINAL_MINIMUM_CONTRAST_RATIO,
    theme: activeTerminalTheme(),
    windowsPty: { backend: 'conpty' }
  };
}

/** Keeps a live terminal's screenReaderMode in step with the shell preference; returns the unsubscribe. */
export function bindTerminalScreenReaderMode(terminal: { options: { screenReaderMode?: boolean } }): () => void {
  return addShellPreferencesChangeListener((preferences) => {
    if (terminal.options.screenReaderMode !== preferences.terminalScreenReaderMode) {
      terminal.options.screenReaderMode = preferences.terminalScreenReaderMode;
    }
  });
}

/** The slice of xterm's buffer the text helpers read. */
export interface TerminalBufferView {
  rows: number;
  buffer: {
    active: {
      baseY: number;
      length: number;
      getLine(index: number): { translateToString(trimRight?: boolean): string } | undefined;
    };
  };
}

function bufferLines(terminal: TerminalBufferView, start: number, end: number): string[] {
  const buffer = terminal.buffer.active;
  const lines: string[] = [];
  for (let index = start; index <= end; index += 1) {
    const line = buffer.getLine(index);
    if (line) lines.push(line.translateToString(true));
  }
  return lines;
}

/** The buffer rows a command's output spans, from its output marker to its end marker (or the last row). */
export function commandOutputText(terminal: TerminalBufferView, record: TerminalCommandRecord): string {
  const buffer = terminal.buffer.active;
  const start = Math.max(0, record.outputStartMarker ?? record.startMarker ?? 0);
  const end = Math.max(start, record.endMarker ?? buffer.baseY + buffer.length - 1);
  return bufferLines(terminal, start, end).join('\n').trim();
}

/** Text near the viewport, bounded to the newest 16000 characters, for Quick Select. */
export function visibleBufferText(terminal: TerminalBufferView): string {
  const buffer = terminal.buffer.active;
  const start = Math.max(0, buffer.baseY);
  const end = Math.min(buffer.baseY + buffer.length - 1, buffer.baseY + terminal.rows + 80);
  return bufferLines(terminal, start, end).join('\n').slice(-16000);
}

type OscParser = { registerOscHandler?: (id: number, handler: (data: string) => boolean) => { dispose: () => void } };

export const SHELL_INTEGRATION_OSC_IDS = [133, 1337, 633] as const;

/** Registers one handler for the shell-integration OSC sequences; returns the disposers. */
export function registerShellIntegrationHandlers(xterm: object, handler: (data: string) => boolean): Array<() => void> {
  const parser = (xterm as { parser?: OscParser }).parser;
  return SHELL_INTEGRATION_OSC_IDS
    .map((id) => parser?.registerOscHandler?.(id, handler))
    .filter((registration): registration is { dispose: () => void } => Boolean(registration))
    .map((registration) => () => registration.dispose());
}
