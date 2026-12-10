/**
 * The island pill's wash: a left-to-right `hi` -> `lo` gradient behind the glance, plus the accent for the play glyph.
 * Pure, no DOM. Every wash is dark: both stops are clamped to the duotone highlight ceiling (L <= 0.115) and the accent
 * is lifted to L >= 0.45, so white glance text keeps >= 6.3:1 and the accent >= 3:1 against either stop.
 *
 *  - Media: the panel's D1 duotone (`duotonePalette`) of the session's art colours, seeded from the app name without art.
 *  - Media with nothing playing, or Weather without a reading: a neutral slate.
 *  - News: a fixed neutral warm-to-cool wash (`NEWS_WASH`).
 *  - Weather: the condition sky of the panel (the same hues as IslandPanelSurface's `data-sky` tints: glow -> hi,
 *    base -> lo), keyed like `glyphFor` (clear / night / partly / partly-night / cloudy / fog / drizzle / rain / snow / storm).
 *  - Takeover: dark red (cpu, both) or dark amber (memory).
 */
import type { MediaSession } from '../../ipc/bindings.js';
import type { IslandTab } from './carousel.js';
import { ACCENT_LUMINANCE, clampLuminance, duotonePalette, HI_LUMINANCE, liftLuminance } from './duotone.js';
import type { IslandAlert } from './island.js';
import { conditionFromCode } from './weatherModel.js';

export interface PillWash {
  hi: string;
  lo: string;
  accent: string;
}

export interface PillWashContext {
  session: MediaSession | null;
  weather: { weatherCode?: unknown; isDay?: unknown } | null;
  takeover: IslandAlert | null;
}

export type PillSkyKey = 'clear' | 'night' | 'partly' | 'partly-night' | 'cloudy' | 'fog' | 'drizzle' | 'rain' | 'snow' | 'storm';

/** Sky tints: hi = the panel's sky glow, lo = its sky base, accent = its curve/rain colour. */
export const PILL_SKY_WASH: Readonly<Record<PillSkyKey, PillWash>> = {
  clear: { hi: '#24467c', lo: '#101a30', accent: '#ffd37a' },
  night: { hi: '#23275e', lo: '#0e1028', accent: '#a9c1ff' },
  partly: { hi: '#2a4166', lo: '#111a2e', accent: '#ffd37a' },
  'partly-night': { hi: '#262b55', lo: '#0f1229', accent: '#a9c1ff' },
  cloudy: { hi: '#343c4a', lo: '#151920', accent: '#c9d4e6' },
  fog: { hi: '#383e48', lo: '#16191f', accent: '#c9d4e6' },
  drizzle: { hi: '#263a56', lo: '#101927', accent: '#9fb6ff' },
  rain: { hi: '#21406a', lo: '#0f1727', accent: '#9fb6ff' },
  snow: { hi: '#384860', lo: '#131b28', accent: '#e3ecff' },
  storm: { hi: '#3a2a62', lo: '#130e23', accent: '#cdb8ff' }
};

/** News: a neutral warm-to-cool wash (warm paper hi, cool slate lo), always inside the contrast floor via `safe`. */
export const NEWS_WASH: PillWash = { hi: '#3a2f2a', lo: '#12182a', accent: '#ffcf9a' };

const NEUTRAL: PillWash = { hi: '#1a1f2c', lo: '#0b0e16', accent: '#8aa7ff' };

const TAKEOVER: Readonly<Record<IslandAlert, PillWash>> = {
  cpu: { hi: '#4a1119', lo: '#17060a', accent: '#ff9aa6' },
  memory: { hi: '#3d3208', lo: '#141003', accent: '#ffe08a' },
  both: { hi: '#4a1119', lo: '#3d3208', accent: '#ffffff' }
};

/** The sky key of a WMO code, with night variants for clear and partly cloudy (mirrors `glyphFor`). */
export function pillSkyKey(weatherCode: unknown, isDay: unknown): PillSkyKey {
  const condition = conditionFromCode(weatherCode);
  const day = isDay !== false;
  if (condition === 'clear') return day ? 'clear' : 'night';
  if (condition === 'partly') return day ? 'partly' : 'partly-night';
  return condition;
}

/** Re-applies the contrast floor to any wash, so a future palette edit cannot break the guarantee. */
const safe = (wash: PillWash): PillWash => ({
  hi: clampLuminance(wash.hi, HI_LUMINANCE),
  lo: clampLuminance(wash.lo, HI_LUMINANCE),
  accent: liftLuminance(wash.accent, ACCENT_LUMINANCE)
});

export function pillWash(page: IslandTab, ctx: PillWashContext): PillWash {
  if (ctx.takeover) return safe(TAKEOVER[ctx.takeover] ?? TAKEOVER.cpu);
  if (page === 'news') return safe(NEWS_WASH);
  if (page === 'weather') {
    const weather = ctx.weather;
    if (!weather || typeof weather !== 'object') return safe(NEUTRAL);
    return safe(PILL_SKY_WASH[pillSkyKey(weather.weatherCode, weather.isDay)]);
  }
  const session = ctx.session;
  if (!session) return safe(NEUTRAL);
  const tone = duotonePalette(session.artPalette ?? null, typeof session.appName === 'string' ? session.appName : '');
  return safe({ hi: tone.hi, lo: tone.lo, accent: tone.accent });
}
