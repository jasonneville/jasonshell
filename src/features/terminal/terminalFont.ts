/** Used only when the `--js-font-mono` token cannot be read (before styles load, or outside a browser). */
export const TERMINAL_FONT_FALLBACK = '"Cascadia Mono", "Cascadia Code", Consolas, ui-monospace, "SFMono-Regular", monospace';

/**
 * xterm needs a literal family string (its canvas renderers cannot resolve `var()`), so the token
 * from `src/ui/tokens.css` is read once per terminal construction. One stack for CSS and xterm.
 */
export function terminalFontFamily(): string {
  if (typeof document === 'undefined') return TERMINAL_FONT_FALLBACK;
  try {
    const value = getComputedStyle(document.documentElement).getPropertyValue('--js-font-mono').trim();
    return value || TERMINAL_FONT_FALLBACK;
  } catch {
    return TERMINAL_FONT_FALLBACK;
  }
}
