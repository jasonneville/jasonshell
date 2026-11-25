/**
 * How opaque a theme's panel tint must be over a system backdrop (acrylic, Mica, blur) for its
 * text to keep its contrast. Pure: the palette in, an alpha out. Used for built-in and custom
 * themes alike; a theme's own surface alpha is never trusted.
 */
type Rgba = { r: number; g: number; b: number; a: number };
type Palette = Readonly<Record<string, string>>;

/**
 * Native follows the theme mode with the window's dark-mode attribute, which bounds what a system
 * backdrop can look like. Contrast is monotone in the background, so the two ends cover the range.
 */
const BACKDROP_RANGE = { dark: [0x00, 0x60], light: [0xa0, 0xff] } as const;
const TEXT_RULES = [
  ['--js-color-text-strong', 4.5],
  ['--js-color-text', 4.5],
  ['--js-color-text-muted', 4.5],
  ['--js-color-text-subtle', 3]
] as const;
/** Every surface a panel can tint with; `--js-bg-surface` is separately editable in custom themes. */
const SURFACES = ['--js-color-surface', '--js-color-surface-raised', '--js-bg-surface'] as const;
/** Surfaces darker than this are dark themes (relative luminance). */
const DARK_LUMINANCE = 0.18;
const MARGIN = 0.03;
/** Below this the desktop competes with the content whatever the contrast ratio says. */
const MIN_ALPHA = 0.72;
/** Above this a backdrop is not visible, so the theme stays opaque. */
const MAX_ALPHA = 0.97;

const gray = (value: number): Rgba => ({ r: value, g: value, b: value, a: 1 });

function composite(over: Rgba, under: Rgba): Rgba {
  const mix = (channel: 'r' | 'g' | 'b') => over[channel] * over.a + under[channel] * (1 - over.a);
  return { r: mix('r'), g: mix('g'), b: mix('b'), a: 1 };
}

function luminance(color: Rgba): number {
  const linear = (channel: number) => {
    const value = channel / 255;
    return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b);
}

function contrast(foreground: Rgba, background: Rgba): number {
  const [high, low] = [luminance(composite(foreground, background)), luminance(background)].sort((a, b) => b - a);
  return (high + 0.05) / (low + 0.05);
}

function splitArguments(value: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let start = 0;
  for (let index = 0; index < value.length; index += 1) {
    if (value[index] === '(') depth += 1;
    else if (value[index] === ')') depth -= 1;
    else if (value[index] === ',' && depth === 0) {
      parts.push(value.slice(start, index).trim());
      start = index + 1;
    }
  }
  return [...parts, value.slice(start).trim()];
}

/** The palette's colour grammar (see `safeColor` in themePalette); null for anything else. */
function parse(value: string, palette: Palette, depth = 0): Rgba | null {
  if (depth > 16) return null;
  if (value === 'transparent') return { r: 0, g: 0, b: 0, a: 0 };
  const alias = value.match(/^var\((--js-[\w-]+)\)$/);
  if (alias) {
    const target = palette[alias[1]];
    return typeof target === 'string' ? parse(target.trim(), palette, depth + 1) : null;
  }
  const hex = value.match(/^#([\da-f]{3,8})$/i)?.[1];
  if (hex && hex.length !== 5 && hex.length !== 7) {
    const digits = hex.length <= 4 ? [...hex].map((digit) => digit + digit).join('') : hex;
    const at = (index: number) => Number.parseInt(digits.slice(index, index + 2), 16);
    return { r: at(0), g: at(2), b: at(4), a: digits.length === 8 ? at(6) / 255 : 1 };
  }
  const rgb = value.match(/^rgba?\(([^()]*)\)$/);
  if (rgb) {
    const channels = rgb[1].split(',').map(Number);
    if ((channels.length !== 3 && channels.length !== 4) || !channels.every(Number.isFinite)) return null;
    return { r: channels[0], g: channels[1], b: channels[2], a: channels[3] ?? 1 };
  }
  const mix = value.match(/^color-mix\((.*)\)$/);
  return mix ? parseMix(splitArguments(mix[1]), palette, depth + 1) : null;
}

function parseMix([space, ...parts]: string[], palette: Palette, depth: number): Rgba | null {
  if (space !== 'in srgb' || parts.length !== 2) return null;
  const weights = parts.map((part) => part.match(/^(.*)\s+(\d+(?:\.\d+)?)%$/));
  const [one, two] = parts.map((part, index) => parse(weights[index]?.[1].trim() ?? part, palette, depth));
  if (!one || !two) return null;
  const given = weights.map((weight) => (weight ? Number(weight[2]) : null));
  const first = given[0] ?? (given[1] === null ? 50 : 100 - given[1]);
  const second = given[1] ?? 100 - first;
  const total = first + second;
  if (total <= 0) return null;
  // Premultiplied, as CSS mixes; weights under 100% in total also fade the result.
  const alpha = (one.a * first + two.a * second) / total;
  const channel = (key: 'r' | 'g' | 'b') => (alpha === 0 ? 0 : (one[key] * one.a * first + two[key] * two.a * second) / total / alpha);
  return { r: channel('r'), g: channel('g'), b: channel('b'), a: alpha * Math.min(1, total / 100) };
}

type Scene = { surfaces: Rgba[]; texts: { color: Rgba; min: number }[]; backdrops: Rgba[] };

function readScene(palette: Palette): Scene | null {
  const color = (token: string) => parse((palette[token] ?? '').trim(), palette);
  const background = color('--js-color-bg');
  const surfaces: Rgba[] = [];
  for (const token of SURFACES) {
    const surface = color(token);
    if (!surface) return null;
    surfaces.push(surface);
  }
  const texts: Scene['texts'] = [];
  for (const [token, min] of TEXT_RULES) {
    const text = color(token);
    if (!text) return null;
    texts.push({ color: text, min });
  }
  if (!background) return null;
  const shown = composite(surfaces[0], composite(background, gray(0)));
  const mode = luminance(shown) < DARK_LUMINANCE ? 'dark' : 'light';
  return { surfaces, texts, backdrops: BACKDROP_RANGE[mode].map(gray) };
}

function holdsAt(scene: Scene, alpha: number): boolean {
  return scene.backdrops.every((backdrop) => scene.surfaces.every((surface) => {
    const background = composite({ ...surface, a: alpha }, backdrop);
    return scene.texts.every(({ color, min }) => contrast(color, background) >= min);
  }));
}

/** The least tint alpha at which every text role holds, or null when even an opaque tint fails. */
export function backdropAlphaFloor(palette: Palette): number | null {
  const scene = readScene(palette);
  if (!scene || !holdsAt(scene, 1)) return null;
  let low = 0;
  let high = 1;
  for (let step = 0; step < 24; step += 1) {
    const middle = (low + high) / 2;
    if (holdsAt(scene, middle)) high = middle;
    else low = middle;
  }
  return high;
}

/** The tint alpha to paint over a system backdrop, or null when the theme must stay opaque. */
export function backdropAlphaFor(palette: Palette): number | null {
  const floor = backdropAlphaFloor(palette);
  if (floor === null) return null;
  const alpha = Math.max(floor + MARGIN, MIN_ALPHA);
  return alpha > MAX_ALPHA ? null : alpha;
}
