import { describe, expect, it } from 'vitest';
import { cityRowView, filterByLabel, todaySpan, type CityRowInput } from '../../src/components/island/weatherView';
import { NOW_MS, forecastFor } from '../support/weatherFixtures';

// Pure helpers behind the city picker rows (src/components/island/weatherView.ts).
const forecast = (over: { minC?: number; maxC?: number; tempC?: number; offsetSeconds?: number } = {}) => {
  const value = forecastFor({ offsetSeconds: over.offsetSeconds, current: over.tempC === undefined ? {} : { tempC: over.tempC } });
  if (over.minC !== undefined) value.daily[0].minC = over.minC;
  if (over.maxC !== undefined) value.daily[0].maxC = over.maxC;
  return value as unknown as NonNullable<CityRowInput['forecast']>;
};
const input = (over: Partial<CityRowInput> = {}): CityRowInput => ({
  label: 'Tokyo, Tokyo, Japan', isDefault: false, isCurrent: false, forecast: forecast(), failed: false,
  nowMs: NOW_MS, units: 'metric', span: { min: 12, max: 22 }, ...over
});
const BAD = /NaN|undefined|\bnull\b|Infinity/;
type View = ReturnType<typeof cityRowView>;
const flatten = (view: View) => [view.sub, view.temp, view.low, view.high, view.label].join(' | ');
const geometryIsFinite = (view: View) => {
  for (const value of [view.bar?.left, view.bar?.width, view.now]) if (value !== undefined && value !== null) expect(Number.isFinite(value)).toBe(true);
};

describe('filterByLabel', () => {
  const items = ['Seattle, Washington, United States', 'Tokyo, Tokyo, Japan', 'London, England, United Kingdom'];
  const by = (query: string) => filterByLabel(items, query, (item) => item);

  it('matches a substring of the label case-insensitively', () => {
    expect(by('TOKYO')).toEqual([items[1]]);
    expect(by('washington')).toEqual([items[0]]);
    expect(by('UNITED')).toEqual([items[0], items[2]]);
  });
  it('trims the query', () => {
    expect(by('  lon  ')).toEqual([items[2]]);
  });
  it('returns everything, as a copy, for an empty or blank query', () => {
    for (const query of ['', ' ', '\t  ']) {
      const result = by(query);
      expect(result).toEqual(items);
      expect(result).not.toBe(items);
    }
  });
  it('returns nothing when nothing matches and never mutates the input', () => {
    const before = [...items];
    expect(by('zzz')).toEqual([]);
    expect(items).toEqual(before);
  });
  it('treats regex characters literally', () => {
    expect(by('.*')).toEqual([]);
    expect(filterByLabel(['a.b', 'axb'], 'a.b', (item) => item)).toEqual(['a.b']);
  });
  it('handles an empty list', () => {
    expect(filterByLabel([], 'x', (item: string) => item)).toEqual([]);
  });
});

describe('todaySpan', () => {
  it('is null for no forecasts or none loaded yet', () => {
    expect(todaySpan([])).toBeNull();
    expect(todaySpan([null, null])).toBeNull();
  });
  it('spans the lowest low and highest high of today across the forecasts', () => {
    expect(todaySpan([forecast({ minC: 5, maxC: 15 }), null, forecast({ minC: -2, maxC: 9 })])).toEqual({ min: -2, max: 15 });
  });
  it('ignores non-finite values instead of poisoning the span', () => {
    const span = todaySpan([forecast({ minC: Number.NaN, maxC: Number.POSITIVE_INFINITY }), forecast({ minC: 4, maxC: 11 })]);
    expect(span).toEqual({ min: 4, max: 11 });
  });
  it('is null when no value is finite', () => {
    expect(todaySpan([forecast({ minC: Number.NaN, maxC: Number.NaN })])).toBeNull();
  });
  it('is safe for a forecast with no daily rows', () => {
    const empty = { ...forecast(), daily: [] } as unknown as NonNullable<CityRowInput['forecast']>;
    expect(() => todaySpan([empty])).not.toThrow();
    expect(todaySpan([empty])).toBeNull();
    expect(todaySpan([empty, forecast({ minC: 1, maxC: 2 })])).toEqual({ min: 1, max: 2 });
  });
});

describe('cityRowView', () => {
  it('loading: placeholders, a name that says so, no data', () => {
    const view = cityRowView(input({ forecast: null }));
    expect(view).toMatchObject({ status: 'loading', glyph: null, sub: 'Loading', temp: '–', low: '–', high: '–', bar: null, now: null });
    expect(view.label).toBe('Tokyo, Tokyo, Japan, loading forecast');
    expect(flatten(view)).not.toMatch(BAD);
  });
  it('error: "Unavailable" and a name that says so', () => {
    const view = cityRowView(input({ forecast: null, failed: true, isDefault: true, isCurrent: true }));
    expect(view).toMatchObject({ status: 'error', sub: 'Unavailable', temp: '–', bar: null, now: null });
    expect(view.label).toBe('Tokyo, Tokyo, Japan, default city, forecast unavailable, showing now');
    expect(flatten(view)).not.toMatch(BAD);
  });
  it('ready: temperature, condition, high, low and local time in the name, bar and now marker on the shared span', () => {
    const view = cityRowView(input({ offsetSeconds: undefined } as never));
    expect(view.status).toBe('ready');
    expect(view.label).toMatch(/^Tokyo, Tokyo, Japan, 20°, Rain, high 22°, low 12°, local time \d{1,2}:\d{2} (AM|PM)$/);
    expect(view).toMatchObject({ temp: '20°', low: '12°', high: '22°' });
    expect(view.sub).toMatch(/^\d{1,2}:\d{2} (AM|PM) · Rain$/);
    expect(view.glyph).toBeTruthy();
    expect(view.bar).toEqual({ left: 0, width: 100 });
    expect(view.now).toBeCloseTo(80, 5);
  });
  it('ready: default and current add "default city" and "showing now" in order', () => {
    const view = cityRowView(input({ isDefault: true, isCurrent: true }));
    expect(view.label).toMatch(/^Tokyo, Tokyo, Japan, default city, 20°, Rain, high 22°, low 12°, local time .+, showing now$/);
  });
  it('imperial units convert the numbers', () => {
    expect(cityRowView(input({ units: 'imperial' }))).toMatchObject({ temp: '68°', low: '54°', high: '72°' });
  });
  it('a failed refresh with data in hand still shows the data', () => {
    expect(cityRowView(input({ failed: true })).status).toBe('ready');
  });
  it('without a span (nothing loaded) there is no bar and no now marker', () => {
    expect(cityRowView(input({ span: null }))).toMatchObject({ bar: null, now: null });
  });
  it('non-finite numbers give placeholders and finite-or-null bar geometry, never NaN', () => {
    const view = cityRowView(input({ forecast: forecast({ minC: Number.NaN, maxC: Number.NaN, tempC: Number.NaN }) }));
    expect(flatten(view)).not.toMatch(BAD);
    expect(view.label).not.toMatch(BAD);
    expect(view.low).toBe('–');
    expect(view.high).toBe('–');
    geometryIsFinite(view);
  });
  it('a poisoned shared span never yields NaN geometry', () => {
    const view = cityRowView(input({ span: { min: Number.NaN, max: Number.NaN } }));
    expect(flatten(view)).not.toMatch(BAD);
    geometryIsFinite(view);
  });
});
