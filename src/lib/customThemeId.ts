/** The one grammar for saved custom theme ids, shared by palette validation and the selection channel. */
export function isCustomThemeId(value: unknown): value is `custom:${string}` {
  return typeof value === 'string' && /^custom:[a-zA-Z0-9_-]{1,100}$/.test(value);
}
