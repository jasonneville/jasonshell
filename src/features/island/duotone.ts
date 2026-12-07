/**
 * Pure colour maths for the island panel's duotone backdrop (D1). No DOM.
 *
 * The art (or, without art, a stand-in) is gradient-mapped through two stops: `lo` for the shadows (the art's secondary
 * colour, clamped near black) and `hi` for the highlights (its dominant colour, clamped dark). Every output pixel is a
 * channel-wise blend of `lo` and `hi`, and relative luminance is convex in the channels, so no pixel is lighter than the
 * lighter stop: white text keeps >= 6.3:1 on any art. `accent` is the dominant colour lifted light for the waveform bars.
 */

export interface ArtColours {
  dominant: string;
  secondary: string;
}

export interface Duotone {
  /** Shadow stop (L <= 0.008). */
  lo: string;
  /** Highlight stop (L <= HI_LUMINANCE). */
  hi: string;
  /** Decorative bar colour (L >= 0.45). */
  accent: string;
  /** `art` when the colours come from the cover, `app` when they are seeded from the app name. */
  source: 'art' | 'app';
}

type Rgb = readonly [number, number, number];

const HEX = /^#[0-9a-f]{6}$/iu;
/** Shadow stop ceiling. */
export const LO_LUMINANCE = 0.008;
/**
 * Highlight stop ceiling. White on L = 0.12 is only 6.18:1 (1.05 / 0.17); 6.3:1 needs L <= 0.1167. 0.115 keeps a margin
 * and channels are floored to 8 bits after scaling, so rounding can only darken.
 */
export const HI_LUMINANCE = 0.115;
/** Accent floor: light enough to read as a bright bar on the dark duotone. */
export const ACCENT_LUMINANCE = 0.45;

const toRgb = (hex: string): Rgb => [1, 3, 5].map((index) => parseInt(hex.slice(index, index + 2), 16) / 255) as unknown as Rgb;
const channelHex = (value: number) => Math.min(255, Math.max(0, value)).toString(16).padStart(2, '0');
const bytesToHex = (bytes: readonly number[]) => `#${bytes.map(channelHex).join('')}`;
const linear = (value: number) => (value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4);
const luminanceOf = ([r, g, b]: Rgb) => 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);

/** WCAG 2.x relative luminance of a `#rrggbb` colour (case-insensitive), 0..1. */
export function relativeLuminance(hex: string): number {
  return luminanceOf(toRgb(hex));
}

/** WCAG contrast ratio of two `#rrggbb` colours: (lighter + 0.05) / (darker + 0.05), symmetric. */
export function contrastRatio(a: string, b: string): number {
  const la = relativeLuminance(a);
  const lb = relativeLuminance(b);
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
}

/**
 * Scales the colour toward black (hue and saturation kept) until its luminance is <= `target`. Colours already at or
 * below the target come back unchanged (lowercased). Channels are floored to 8 bits, so the result never exceeds it.
 */
export function clampLuminance(hex: string, target: number): string {
  const rgb = toRgb(hex);
  if (luminanceOf(rgb) <= target) return hex.toLowerCase();
  let low = 0;
  let high = 1;
  for (let step = 0; step < 30; step += 1) {
    const mid = (low + high) / 2;
    if (luminanceOf(rgb.map((value) => value * mid) as unknown as Rgb) > target) high = mid;
    else low = mid;
  }
  let bytes = rgb.map((value) => Math.floor(value * low * 255));
  // Belt and braces: flooring after a scale that fits can only darken, but never trust float edges with a guarantee.
  while (luminanceOf(bytes.map((value) => value / 255) as unknown as Rgb) > target && bytes.some((value) => value > 0)) {
    bytes = bytes.map((value) => Math.max(0, value - 1));
  }
  return bytesToHex(bytes);
}

/**
 * Mixes the colour toward white until its luminance is >= `target` (decorative accents only). Brighter colours come back
 * unchanged (lowercased). Channels are ceiled to 8 bits, so the result never falls short of the target.
 */
export function liftLuminance(hex: string, target: number): string {
  const rgb = toRgb(hex);
  if (luminanceOf(rgb) >= target) return hex.toLowerCase();
  const mix = (amount: number) => rgb.map((value) => value + (1 - value) * amount) as unknown as Rgb;
  let low = 0;
  let high = 1;
  for (let step = 0; step < 30; step += 1) {
    const mid = (low + high) / 2;
    if (luminanceOf(mix(mid)) < target) low = mid;
    else high = mid;
  }
  return bytesToHex(mix(high).map((value) => Math.ceil(value * 255 - 1e-9)));
}

/** FNV-1a over the first 256 UTF-16 units: a stable, cheap hue seed for any app name. */
function hashName(name: string): number {
  let hash = 0x811c9dc5;
  const length = Math.min(name.length, 256);
  for (let index = 0; index < length; index += 1) {
    hash ^= name.charCodeAt(index);
    hash = Math.imul(hash, 0x01000193);
  }
  return hash >>> 0;
}

function hslToHex(hue: number, saturation: number, lightness: number): string {
  const chroma = (1 - Math.abs(2 * lightness - 1)) * saturation;
  const segment = (((hue % 360) + 360) % 360) / 60;
  const x = chroma * (1 - Math.abs((segment % 2) - 1));
  const [r, g, b] = segment < 1 ? [chroma, x, 0] : segment < 2 ? [x, chroma, 0] : segment < 3 ? [0, chroma, x]
    : segment < 4 ? [0, x, chroma] : segment < 5 ? [x, 0, chroma] : [chroma, 0, x];
  const offset = lightness - chroma / 2;
  return bytesToHex([r, g, b].map((value) => Math.round((value + offset) * 255)));
}

/** Seeds for an app without art colours: a hue from its name, a bright dominant and a deep, slightly shifted secondary. */
function appColours(appName: string): ArtColours {
  const hue = hashName(appName) % 360;
  return { dominant: hslToHex(hue, 0.72, 0.56), secondary: hslToHex(hue + 24, 0.6, 0.2) };
}

const usable = (palette: ArtColours | null | undefined): palette is ArtColours =>
  !!palette && typeof palette.dominant === 'string' && typeof palette.secondary === 'string'
  && HEX.test(palette.dominant) && HEX.test(palette.secondary);

/** The two gradient-map stops and the bar accent for a session: from the art colours, else seeded by the app name. */
export function duotonePalette(palette: ArtColours | null, appName: string): Duotone {
  const source = usable(palette) ? 'art' : 'app';
  const { dominant, secondary } = source === 'art' ? (palette as ArtColours) : appColours(String(appName ?? ''));
  return {
    lo: clampLuminance(secondary, LO_LUMINANCE),
    hi: clampLuminance(dominant, HI_LUMINANCE),
    accent: liftLuminance(dominant, ACCENT_LUMINANCE),
    source
  };
}
