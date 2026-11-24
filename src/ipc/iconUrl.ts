// Icon and preview URLs served by the native `icon` protocol (src-tauri/src/icon_store).
//
// Rust sends complete URLs: `http://icon.localhost/<32 hex>` for icons and
// `http://icon.localhost/preview/<32 hex>` for window previews (`icon://localhost/...` off Windows).
// The hash is content-derived but the bytes live only in the running process, so a URL is valid
// for the current run: never persist one (nothing in localStorage or on disk does). Anything that is not exactly that shape (a stale
// `data:` URL saved by an older build, a foreign URL) is dropped, never rendered.

const ICON_URL_PATTERN = /^(?:http:\/\/icon\.localhost|icon:\/\/localhost)\/(?:preview\/)?[0-9a-f]{32}$/u;

export function isIconUrl(value: unknown): value is string {
  return typeof value === 'string' && ICON_URL_PATTERN.test(value);
}

/** The URL when it is a valid icon-protocol URL, otherwise `''` (the renderer shows its glyph). */
export function sanitizeIconUrl(value: unknown): string {
  return isIconUrl(value) ? value : '';
}
