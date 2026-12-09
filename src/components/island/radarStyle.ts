// Base map style of the island weather radar: OpenFreeMap (OpenMapTiles schema) vector tiles drawn in a dark, strictly
// greyscale palette, so the only colour on the map is the RainViewer precipitation laid over it. Every url uses the
// `jsmap://` scheme that radarMap.ts routes through the `weather_map_resource` command (no direct network, no CSP change).
// Labels read the user's language: `mapLanguage` picks the OpenMapTiles `name:<lang>` from the browser languages and every
// symbol layer falls back through a coalesce chain. Pure data only: this module never imports maplibre-gl.
import type { StyleSpecification } from 'maplibre-gl';

/** Zoom range and the home zoom of the radar map (MapLibre 512 px tiles: the old raster map's 5 / 8 / 12). */
export const RADAR_MIN_ZOOM = 4;
export const RADAR_MAX_ZOOM = 11;
export const RADAR_HOME_ZOOM = 7;

/**
 * The url sent to `weather_map_resource`. MapLibre fills the glyph template with a raw `replace('{fontstack}', ...)`, so a
 * font stack arrives with literal spaces; Rust accepts only the `%20` form. Spaces become `%20`, nothing else is touched (no
 * decoding), and an already-encoded url is returned unchanged.
 */
export function toResourceUrl(url: string): string {
  return url.replace(/ /g, '%20');
}

/** Credit line shown on the map (base map data, its schema, the tile host and the radar source). */
export const RADAR_ATTRIBUTION = '© OpenFreeMap © OpenMapTiles © OpenStreetMap contributors · Radar: RainViewer';

/** Languages OpenMapTiles carries as `name:<lang>` and the glyph fonts can draw, written in Latin script. */
const LATIN = new Set([
  'az', 'br', 'bs', 'ca', 'co', 'cs', 'cy', 'da', 'de', 'eo', 'es', 'et', 'eu', 'fi', 'fr', 'fy', 'ga', 'gd', 'hr', 'hu', 'id',
  'is', 'it', 'ku', 'la', 'lb', 'lt', 'lv', 'mt', 'nl', 'no', 'oc', 'pl', 'pt', 'rm', 'ro', 'sk', 'sl', 'sq', 'sv', 'tr'
]);
/** Supported languages in other scripts (CJK is drawn by the local ideograph font, the rest by the glyph fonts). */
const NON_LATIN = new Set(['be', 'bg', 'el', 'ja', 'kk', 'ko', 'mk', 'ru', 'sr', 'uk']);
// Not supported on purpose (fall back to en): right-to-left and Indic / complex-shaping scripts (ar, he, fa, ur, hi, ta, th, ...),
// which MapLibre cannot shape without the RTL plugin. A documented gap.

/** The OpenMapTiles name language for the first supported entry of `languages`: 'ja', 'de', 'zh-Hant', ... or 'en'. */
export function mapLanguage(languages: readonly string[] = typeof navigator === 'undefined' ? [] : navigator.languages ?? []): string {
  for (const tag of languages) {
    let locale: Intl.Locale;
    try {
      locale = new Intl.Locale(tag);
    } catch {
      continue;
    }
    let base = locale.language.toLowerCase();
    // OpenMapTiles has one Norwegian name (`name:no`) for Bokmål and Nynorsk.
    if (base === 'nb' || base === 'nn') base = 'no';
    if (base === 'zh') {
      const script = locale.script ?? (['TW', 'HK', 'MO'].includes(locale.region ?? '') ? 'Hant' : locale.maximize().script);
      return script === 'Hant' ? 'zh-Hant' : 'zh-Hans';
    }
    if (base === 'en' || LATIN.has(base) || NON_LATIN.has(base)) return base;
  }
  return 'en';
}

/** CSS font-family MapLibre draws CJK labels with (locally, no glyph download); generic sans-serif for other languages. */
export function localIdeographFont(lang: string): string {
  switch (lang) {
    case 'ja': return "'Yu Gothic UI', 'Meiryo', sans-serif";
    case 'zh-Hans': return "'Microsoft YaHei UI', sans-serif";
    case 'zh-Hant': return "'Microsoft JhengHei UI', sans-serif";
    case 'ko': return "'Malgun Gothic', sans-serif";
    default: return 'sans-serif';
  }
}

/** The label text expression: the user's language, then English, then (Latin locales) the Latin name, then the local name. */
function nameField(lang: string): unknown[] {
  const keys = lang === 'en'
    ? ['name:en', 'name:latin']
    : lang.startsWith('zh-')
      ? [`name:${lang}`, 'name:zh', 'name:en']
      : NON_LATIN.has(lang)
        ? [`name:${lang}`, 'name:en']
        : [`name:${lang}`, 'name:en', 'name:latin'];
  return ['coalesce', ...[...keys, 'name'].map((key) => ['get', key])];
}

// Palette (all near-neutral: no channel spread above 40, so nothing reads as rain).
const BACKGROUND = '#0e1420';
const WATER = '#0a0f18';
const LAND = '#121927';
const BOUNDARY = '#3a4458';
const ROAD_MINOR = '#2a3346';
const ROAD_SECONDARY = '#313b50';
const ROAD_MAJOR = '#3a455c';
const LABEL = '#c9d2e3';
const LABEL_SOFT = '#9aa3b4';
const HALO = 'rgba(10, 14, 22, 0.9)';
const REGULAR = ['Noto Sans Regular'];
const BOLD = ['Noto Sans Bold'];

const SOURCE = 'openmaptiles';

/** The base map style for labels in `lang` (see `mapLanguage`). Radar raster layers are added later, below the first symbol layer. */
export function buildRadarStyle(lang: string): StyleSpecification {
  const text = nameField(lang);
  const roads = (id: string, classes: string[], minzoom: number, color: string, width: [number, number, number, number]) => ({
    id,
    type: 'line',
    source: SOURCE,
    'source-layer': 'transportation',
    minzoom,
    filter: ['match', ['get', 'class'], classes, true, false],
    layout: { 'line-cap': 'round', 'line-join': 'round' },
    paint: { 'line-color': color, 'line-width': ['interpolate', ['linear'], ['zoom'], width[0], width[1], width[2], width[3]] }
  });
  const label = (id: string, filter: unknown[], minzoom: number, maxzoom: number, font: string[], size: [number, number, number, number], color: string) => ({
    id,
    type: 'symbol',
    source: SOURCE,
    'source-layer': 'place',
    minzoom,
    maxzoom,
    filter,
    layout: {
      'text-field': text,
      'text-font': font,
      'text-size': ['interpolate', ['linear'], ['zoom'], size[0], size[1], size[2], size[3]],
      'text-max-width': 8,
      'text-padding': 4
    },
    paint: { 'text-color': color, 'text-halo-color': HALO, 'text-halo-width': 1.4, 'text-halo-blur': 0.4 }
  });

  return {
    version: 8,
    name: `jasonshell-radar-${lang}`,
    glyphs: 'jsmap://ofm/fonts/{fontstack}/{range}.pbf',
    sources: { [SOURCE]: { type: 'vector', url: 'jsmap://ofm/planet' } },
    layers: [
      { id: 'background', type: 'background', paint: { 'background-color': BACKGROUND } },
      { id: 'landcover', type: 'fill', source: SOURCE, 'source-layer': 'landcover', paint: { 'fill-color': LAND, 'fill-opacity': 0.7 } },
      { id: 'park', type: 'fill', source: SOURCE, 'source-layer': 'park', paint: { 'fill-color': LAND, 'fill-opacity': 0.6 } },
      { id: 'water', type: 'fill', source: SOURCE, 'source-layer': 'water', paint: { 'fill-color': WATER } },
      {
        id: 'waterway', type: 'line', source: SOURCE, 'source-layer': 'waterway', minzoom: 8,
        paint: { 'line-color': WATER, 'line-width': ['interpolate', ['linear'], ['zoom'], 8, 0.5, 12, 1.5] }
      },
      {
        id: 'boundary', type: 'line', source: SOURCE, 'source-layer': 'boundary',
        filter: ['all', ['<=', ['get', 'admin_level'], 4], ['!=', ['get', 'maritime'], 1]],
        layout: { 'line-join': 'round' },
        paint: {
          'line-color': BOUNDARY,
          'line-width': ['interpolate', ['linear'], ['zoom'], 4, 0.6, 11, 1.4],
          'line-dasharray': [3, 2]
        }
      },
      roads('road-minor', ['tertiary', 'minor', 'service'], 11, ROAD_MINOR, [11, 0.4, 14, 1.6]),
      roads('road-secondary', ['secondary'], 9, ROAD_SECONDARY, [9, 0.5, 14, 2]),
      roads('road-major', ['motorway', 'trunk', 'primary'], 7, ROAD_MAJOR, [7, 0.6, 14, 3]),
      label('place-minor', ['match', ['get', 'class'], ['town', 'village', 'suburb'], true, false], 8, 24, REGULAR, [8, 10, 12, 13], LABEL_SOFT),
      label('place-city', ['==', ['get', 'class'], 'city'], 3, 24, BOLD, [4, 11, 10, 15], LABEL),
      label('place-region', ['match', ['get', 'class'], ['country', 'state'], true, false], 0, 7, BOLD, [3, 11, 7, 13], LABEL_SOFT)
    ]
  } as StyleSpecification;
}
