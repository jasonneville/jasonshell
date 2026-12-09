import { afterEach, describe, expect, it, vi } from 'vitest';
import { RADAR_ATTRIBUTION, buildRadarStyle, localIdeographFont, mapLanguage, toResourceUrl } from '../../src/components/island/radarStyle';

// Radar base map style (OpenFreeMap vector tiles through the jsmap:// protocol) and its localisation, pure functions only.
//   mapLanguage(languages = navigator.languages): the OpenMapTiles name:<lang> the labels use. zh with Hant or TW/HK/MO -> zh-Hant,
//     other zh -> zh-Hans; the first supported base language wins, else 'en'; RTL / Indic scripts map to 'en' (documented gap).
//   buildRadarStyle(lang): StyleSpecification v8. Every symbol layer's text-field is a coalesce chain: Latin-script locales
//     name:<lang> -> name:en -> name:latin -> name; non-Latin locales name:<lang> -> name:en -> name; zh adds name:zh after the
//     specific one; en is name:en -> name:latin -> name. All urls are jsmap://, no sprite, greyscale paint only (colour means rain).
afterEach(() => vi.restoreAllMocks());

describe('mapLanguage', () => {
  it.each([
    [['ja-JP'], 'ja'], [['en-US'], 'en'], [['zh-TW'], 'zh-Hant'], [['zh-CN'], 'zh-Hans'], [['pt-BR'], 'pt'],
    [['zh-HK'], 'zh-Hant'], [['zh-MO'], 'zh-Hant'], [['zh-Hant'], 'zh-Hant'], [['zh-Hant-CN'], 'zh-Hant'], [['zh-Hans-SG'], 'zh-Hans'], [['zh'], 'zh-Hans'],
    [['de-DE'], 'de'], [['DE-de'], 'de'], [['fr-CA'], 'fr'], [['ko-KR'], 'ko'], [['ru-RU'], 'ru'], [['es-419'], 'es'],
    [['nb-NO'], 'no'], [['nn-NO'], 'no'], [['no'], 'no'], [['nb'], 'no']
  ])('%j -> %s', (languages, expected) => {
    expect(mapLanguage(languages as string[])).toBe(expected);
  });

  it.each([['ar'], ['ar-SA'], ['he-IL'], ['fa-IR'], ['ur-PK'], ['hi-IN']])('%s has no usable map name and falls back to en', (tag) => {
    expect(mapLanguage([tag])).toBe('en');
  });

  it('falls back to en for unknown, malformed and empty lists', () => {
    expect(mapLanguage(['xx-YY'])).toBe('en');
    expect(mapLanguage(['not a locale!!'])).toBe('en');
    expect(mapLanguage([''])).toBe('en');
    expect(mapLanguage([])).toBe('en');
  });

  it('takes the first supported language of the list, skipping unsupported and malformed ones', () => {
    expect(mapLanguage(['xx', 'de-DE', 'ja'])).toBe('de');
    expect(mapLanguage(['??', 'ar', 'fr'])).toBe('fr');
  });

  it('defaults to navigator.languages', () => {
    vi.spyOn(navigator, 'languages', 'get').mockReturnValue(['ja-JP', 'en-US']);
    expect(mapLanguage()).toBe('ja');
    vi.spyOn(navigator, 'languages', 'get').mockReturnValue([]);
    expect(mapLanguage()).toBe('en');
  });
});

type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
const textFieldKeys = (expression: Json): string[] | null => {
  if (!Array.isArray(expression)) return null;
  if (expression[0] === 'coalesce') return expression.slice(1).map((part) => (Array.isArray(part) && part[0] === 'get' ? String(part[1]) : '?'));
  for (const part of expression) { const found = textFieldKeys(part); if (found) return found; }
  return null;
};
const style = (lang: string) => buildRadarStyle(lang) as unknown as { version: number; sprite?: unknown; glyphs: string; sources: Record<string, Record<string, unknown>>; layers: Array<Record<string, any>> };
const symbols = (lang: string) => style(lang).layers.filter((layer) => layer.type === 'symbol');

describe('buildRadarStyle: labels', () => {
  const CHAINS: Array<[string, string[]]> = [
    ['en', ['name:en', 'name:latin', 'name']],
    ['de', ['name:de', 'name:en', 'name:latin', 'name']],
    ['pt', ['name:pt', 'name:en', 'name:latin', 'name']],
    ['fr', ['name:fr', 'name:en', 'name:latin', 'name']],
    ['ja', ['name:ja', 'name:en', 'name']],
    ['ko', ['name:ko', 'name:en', 'name']],
    ['ru', ['name:ru', 'name:en', 'name']],
    ['zh-Hans', ['name:zh-Hans', 'name:zh', 'name:en', 'name']],
    ['zh-Hant', ['name:zh-Hant', 'name:zh', 'name:en', 'name']]
  ];
  it.each(CHAINS)('%s: every symbol layer reads the coalesce chain %j', (lang, chain) => {
    const layers = symbols(lang);
    expect(layers.length).toBeGreaterThan(0);
    for (const layer of layers) expect(textFieldKeys(layer.layout['text-field']), layer.id).toEqual(chain);
  });

  it('a style carries only its own language (de never mentions name:ja and vice versa)', () => {
    expect(JSON.stringify(buildRadarStyle('de'))).not.toContain('name:ja');
    expect(JSON.stringify(buildRadarStyle('ja'))).not.toContain('name:de');
  });

  it('has a place label layer and uses only allowlisted glyph fonts', () => {
    const layers = symbols('en');
    expect(layers.some((layer) => layer['source-layer'] === 'place')).toBe(true);
    for (const layer of layers) {
      for (const font of layer.layout['text-font'] as string[]) expect(['Noto Sans Regular', 'Noto Sans Bold'], layer.id).toContain(font);
    }
  });
});

describe('buildRadarStyle: structure', () => {
  it('is a v8 style over one vector source and a glyph template, all on the jsmap:// scheme, with no sprite', () => {
    const s = style('en');
    expect(s.version).toBe(8);
    expect(s.sprite).toBeUndefined();
    expect(s.glyphs).toBe('jsmap://ofm/fonts/{fontstack}/{range}.pbf');
    expect(s.sources.openmaptiles).toMatchObject({ type: 'vector', url: 'jsmap://ofm/planet' });
    expect(Object.keys(s.sources)).toEqual(['openmaptiles']);
    expect(JSON.stringify(s)).not.toMatch(/https?:\/\//i);
  });

  it('has a background first, unique layer ids and a compact layer count', () => {
    const { layers } = style('en');
    expect(layers[0]).toMatchObject({ type: 'background' });
    expect(new Set(layers.map((layer) => layer.id)).size).toBe(layers.length);
    expect(layers.length).toBeGreaterThanOrEqual(8);
    expect(layers.length).toBeLessThanOrEqual(24);
    for (const layer of layers.filter((entry) => entry.type !== 'background')) expect(layer.source, layer.id).toBe('openmaptiles');
  });

  it('draws water, boundaries (dashed) and roads, with symbols on top so radar can slot beneath the first symbol', () => {
    const { layers } = style('en');
    const sourceLayers = new Set(layers.map((layer) => layer['source-layer']).filter(Boolean));
    for (const name of ['water', 'boundary', 'transportation', 'place']) expect(sourceLayers.has(name), name).toBe(true);
    expect(layers.some((layer) => layer['source-layer'] === 'boundary' && layer.paint?.['line-dasharray'])).toBe(true);
    const firstSymbol = layers.findIndex((layer) => layer.type === 'symbol');
    expect(firstSymbol).toBeGreaterThan(0);
    expect(layers.slice(firstSymbol).every((layer) => layer.type === 'symbol')).toBe(true);
  });

  it('is greyscale: every colour is neutral or a faint cool tint, so any strong colour on the map is rain', () => {
    const colors: string[] = [];
    const walk = (value: Json) => {
      if (typeof value === 'string' && /^(#[0-9a-f]{3,8}|rgba?\(.*\)|hsla?\(.*\))$/i.test(value.trim())) colors.push(value.trim());
      else if (Array.isArray(value)) value.forEach(walk);
      else if (value && typeof value === 'object') Object.values(value).forEach(walk);
    };
    for (const layer of style('en').layers) walk((layer.paint ?? {}) as Json);
    expect(colors.length).toBeGreaterThan(4);
    for (const color of colors) {
      let channels: number[];
      if (color.startsWith('#')) {
        const hex = color.slice(1);
        const full = hex.length <= 4 ? [...hex].map((c) => c + c).join('') : hex;
        channels = [0, 2, 4].map((i) => parseInt(full.slice(i, i + 2), 16));
      } else {
        expect(color, 'only hex and rgb() colours').toMatch(/^rgba?\(/i);
        channels = (color.match(/-?\d+(?:\.\d+)?/g) ?? []).slice(0, 3).map(Number);
      }
      expect(Math.max(...channels) - Math.min(...channels), color).toBeLessThanOrEqual(40);
    }
  });
});

describe('RADAR_ATTRIBUTION', () => {
  it('credits the base map data and the radar, exactly', () => {
    expect(RADAR_ATTRIBUTION).toBe('© OpenFreeMap © OpenMapTiles © OpenStreetMap contributors · Radar: RainViewer');
  });
});

describe('localIdeographFont', () => {
  it('picks a Windows UI font stack per script and generic sans-serif otherwise', () => {
    expect(localIdeographFont('ja')).toMatch(/Yu Gothic UI.*Meiryo.*sans-serif/);
    expect(localIdeographFont('zh-Hans')).toMatch(/Microsoft YaHei UI.*sans-serif/);
    expect(localIdeographFont('zh-Hant')).toMatch(/Microsoft JhengHei UI.*sans-serif/);
    expect(localIdeographFont('ko')).toMatch(/Malgun Gothic.*sans-serif/);
    expect(localIdeographFont('en')).toBe('sans-serif');
    expect(localIdeographFont('de')).toBe('sans-serif');
  });
});

describe('toResourceUrl', () => {
  // MapLibre fills the glyph template with a raw string replace, so the font name keeps literal spaces; the Rust grammar wants %20.
  const glyphs = 'jsmap://ofm/fonts/{fontstack}/{range}.pbf';
  it('turns the literal spaces of a MapLibre glyph url into %20 and nothing else', () => {
    const built = glyphs.replace('{fontstack}', 'Noto Sans Regular').replace('{range}', '0-255');
    expect(built).toBe('jsmap://ofm/fonts/Noto Sans Regular/0-255.pbf');
    expect(toResourceUrl(built)).toBe('jsmap://ofm/fonts/Noto%20Sans%20Regular/0-255.pbf');
    expect(toResourceUrl(glyphs.replace('{fontstack}', 'Noto Sans Bold').replace('{range}', '65280-65535'))).toBe('jsmap://ofm/fonts/Noto%20Sans%20Bold/65280-65535.pbf');
  });
  it('leaves urls without spaces untouched (already-encoded, tiles, radar, TileJSON), and is idempotent', () => {
    for (const url of [
      'jsmap://ofm/planet', 'jsmap://ofm/planet/20261201_000000_pt/7/20/43.pbf', 'jsmap://rv/a1b2c3d4e5f60000/7/20/43',
      'jsmap://ofm/fonts/Noto%20Sans%20Regular/0-255.pbf', 'jsmap://ofm/planet/../x?y=%2f#z\\'
    ]) expect(toResourceUrl(url)).toBe(url);
    expect(toResourceUrl(toResourceUrl('jsmap://ofm/fonts/Noto Sans Regular/0-255.pbf'))).toBe('jsmap://ofm/fonts/Noto%20Sans%20Regular/0-255.pbf');
  });
  it('does not decode or otherwise rewrite: only the space character changes', () => {
    expect(toResourceUrl('jsmap://a b%2Fc')).toBe('jsmap://a%20b%2Fc');
  });
});
