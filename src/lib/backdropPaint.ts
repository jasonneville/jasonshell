import type { BackdropEffect } from '../ipc/surfaceVisuals.js';
import { backdropAlphaFor } from './backdropTint.js';

/**
 * Native sets this global before the document loads when it built the window with a system
 * backdrop, so the first frame already has the tint. Absent means opaque.
 */
export const SURFACE_BACKDROP_KEY = '__JASONSHELL_BACKDROP__';

type ActiveEffect = Exclude<BackdropEffect, 'opaque'>;
type Palette = Readonly<Record<string, string>>;
export type BackdropElementLike = {
  dataset: Record<string, string | undefined>;
  style?: { setProperty?(name: string, value: string): void; removeProperty?(name: string): unknown };
};

const ACTIVE_EFFECTS: readonly unknown[] = ['acrylic', 'mica', 'blurFallback'] satisfies ActiveEffect[];

/** Anything that is not a known effect paints opaque: the only state that is always readable. */
function activeEffect(value: unknown): ActiveEffect | null {
  return ACTIVE_EFFECTS.includes(value) ? value as ActiveEffect : null;
}

export function isBackdropEffect(value: unknown): value is BackdropEffect {
  return value === 'opaque' || activeEffect(value) !== null;
}

let effect = activeEffect((globalThis as Record<string, unknown>)[SURFACE_BACKDROP_KEY]);
let painted: { element: BackdropElementLike; palette: Palette } | null = null;

/**
 * Paint (or clear) the panel tint for the theme that was just applied to `element`. The tint
 * exists only while native has a backdrop on this window and the theme's text holds over it.
 */
export function paintBackdropTint(element: BackdropElementLike, palette: Palette): void {
  painted = { element, palette };
  const alpha = effect ? backdropAlphaFor(palette) : null;
  if (effect && alpha !== null) {
    element.style?.setProperty?.('--js-backdrop-alpha', alpha.toFixed(4));
    element.dataset.shellBackdropActive = effect;
  } else if (element.dataset.shellBackdropActive !== undefined) {
    delete element.dataset.shellBackdropActive;
    element.style?.removeProperty?.('--js-backdrop-alpha');
  }
}

/** Native's current effect for this window; repaints the applied theme. */
export function setBackdropEffect(value: unknown): void {
  effect = activeEffect(value);
  if (painted) paintBackdropTint(painted.element, painted.palette);
}
