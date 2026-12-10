// Weather tab pure model (RED until src/features/island/weatherModel.ts exists). No DOM, no IPC, no clock reads.
//
// Contract (see the island carousel + weather brief; every name below is exported from weatherModel.ts):
//   conditionFromCode(code)        WMO weather code -> 'clear'|'partly'|'cloudy'|'fog'|'drizzle'|'rain'|'snow'|'storm'
//                                  0 clear; 1-2 partly; 3 cloudy; 45,48 fog; 51-57 drizzle; 61-67 + 80-82 rain;
//                                  71-77 + 85-86 snow; 95-99 storm. Anything else (NaN, -1, 4, 999, non-number) is
//                                  'cloudy' and never throws.
//   conditionLabel(c, isDay=true)  'clear' -> 'Sunny'|'Clear' by day, 'Clear' at night; 'partly' 'Partly cloudy';
//                                  'cloudy' 'Cloudy'; 'fog' 'Fog'; 'drizzle' 'Drizzle'; 'rain' 'Rain'; 'snow' 'Snow';
//                                  'storm' 'Thunderstorm' (a trailing s is tolerated).
//   resolveUnits(pref, locale)     'metric'|'imperial' pass through; 'auto' -> imperial for region US, LR, MM else metric.
//   tempValue(c, u) / formatTemp   whole degrees (Math.round), never "-0"; formatTemp appends the degree sign only.
//   formatWind(kmh, u)             '14 km/h' | '9 mph' (whole numbers).
//   compassPoint(deg)              8 points N NE E SE S SW W NW, wraps, tolerates negatives and > 360.
//   uvLabel(uv) / aqiLabel(aqi)    boundaries below.
//   precipHeadline(minutely, nowIso)  minutely = [{ time: local ISO 'YYYY-MM-DDTHH:mm', precipMm }]; wet = isWetMm(precipMm) = finite && > 0.
//                                  optional kind 'drizzle'|'rain'|'snow'|'sleet'|null names the precipitation (default Rain).
//   isWetMm(mm)                    true for any finite mm > 0.
//   sunTile(nowLocalIso, sunriseIso, sunsetIso) -> { label, time, detail }
//   formatLocalTime(iso)           '3:05 PM' (no timezone math, minutes always shown); invalid input -> ''.
//   formatUpdated(fetchedAtMs, nowMs)
//   parseWeatherState / DEFAULT_WEATHER_STATE / MAX_CITIES / cityLabel
import assert from 'node:assert/strict';
import test from 'node:test';
import {
  DEFAULT_WEATHER_STATE,
  MAX_CITIES,
  aqiLabel,
  cityLabel,
  compassPoint,
  conditionFromCode,
  conditionLabel,
  formatLocalTime,
  formatTemp,
  formatUpdated,
  formatWind,
  isWetMm,
  parseRadarSplit,
  parseWeatherState,
  precipHeadline,
  resolveUnits,
  sunTile,
  tempValue,
  uvLabel,
  withRadarSplit
} from '../dist-tests/features/island/weatherModel.js';

const CONDITIONS = ['clear', 'partly', 'cloudy', 'fog', 'drizzle', 'rain', 'snow', 'storm'];
const range = (from, to) => Array.from({ length: to - from + 1 }, (_, index) => from + index);

// ------------------------------------------------------------------------------------------------ WMO mapping

test('WMO codes map to the eight conditions on every documented code', () => {
  const expected = new Map();
  expected.set(0, 'clear');
  for (const code of [1, 2]) expected.set(code, 'partly');
  expected.set(3, 'cloudy');
  for (const code of [45, 48]) expected.set(code, 'fog');
  for (const code of range(51, 57)) expected.set(code, 'drizzle');
  for (const code of [...range(61, 67), ...range(80, 82)]) expected.set(code, 'rain');
  for (const code of [...range(71, 77), 85, 86]) expected.set(code, 'snow');
  for (const code of [95, 96, 99]) expected.set(code, 'storm');
  for (const [code, condition] of expected) assert.equal(conditionFromCode(code), condition, `code ${code}`);
});

test('unknown, fractional and non-numeric codes fall back to a valid condition without throwing', () => {
  for (const code of [-1, 4, 10, 44, 50, 60, 70, 78, 79, 83, 90, 100, 999, Number.NaN, Number.POSITIVE_INFINITY, undefined, null, '61', {}]) {
    const condition = conditionFromCode(code);
    assert.ok(CONDITIONS.includes(condition), `${String(code)} -> ${condition}`);
  }
  assert.equal(conditionFromCode(Number.NaN), 'cloudy');
  assert.equal(conditionFromCode(999), 'cloudy');
});

test('condition labels are human text; clear differs only by day and night', () => {
  assert.match(conditionLabel('clear', true), /^(Sunny|Clear)$/);
  assert.equal(conditionLabel('clear', false), 'Clear');
  assert.equal(conditionLabel('partly'), 'Partly cloudy');
  assert.equal(conditionLabel('cloudy'), 'Cloudy');
  assert.equal(conditionLabel('fog'), 'Fog');
  assert.equal(conditionLabel('drizzle'), 'Drizzle');
  assert.equal(conditionLabel('rain'), 'Rain');
  assert.equal(conditionLabel('snow'), 'Snow');
  assert.match(conditionLabel('storm'), /^Thunderstorms?$/);
  for (const condition of CONDITIONS) assert.ok(conditionLabel(condition, false).length > 0);
});

// ------------------------------------------------------------------------------------------------ units

test('resolveUnits: auto follows the locale region, explicit preferences always win', () => {
  assert.equal(resolveUnits('auto', 'en-US'), 'imperial');
  assert.equal(resolveUnits('auto', 'es-US'), 'imperial');
  assert.equal(resolveUnits('auto', 'en-LR'), 'imperial');
  assert.equal(resolveUnits('auto', 'my-MM'), 'imperial');
  for (const locale of ['en-GB', 'de-DE', 'fr-CA', 'ja-JP', 'en', 'de', '', 'not a locale']) {
    assert.equal(resolveUnits('auto', locale), 'metric', locale);
  }
  assert.equal(resolveUnits('metric', 'en-US'), 'metric');
  assert.equal(resolveUnits('imperial', 'de-DE'), 'imperial');
});

test('temperatures round to whole degrees, convert exactly and never print -0 or NaN', () => {
  assert.equal(formatTemp(21.4, 'metric'), '21°');
  assert.equal(formatTemp(21.5, 'metric'), '22°');
  assert.equal(formatTemp(0, 'imperial'), '32°');
  assert.equal(formatTemp(21, 'imperial'), '70°');
  assert.equal(formatTemp(100, 'imperial'), '212°');
  assert.match(formatTemp(-40, 'metric'), /^[-−]40°$/);
  assert.equal(formatTemp(-40, 'imperial').replace('−', '-'), '-40°');
  assert.equal(formatTemp(-0.4, 'metric'), '0°');
  assert.equal(tempValue(21.4, 'metric'), 21);
  assert.equal(tempValue(0, 'imperial'), 32);
  assert.equal(tempValue(100, 'imperial'), 212);
  assert.ok(Object.is(tempValue(-0.4, 'metric'), 0), 'no negative zero');
  assert.doesNotMatch(formatTemp(Number.NaN, 'metric'), /NaN|undefined/);
});

test('wind formats as whole km/h or mph', () => {
  assert.equal(formatWind(14, 'metric'), '14 km/h');
  assert.equal(formatWind(14.4, 'metric'), '14 km/h');
  assert.equal(formatWind(14.6, 'metric'), '15 km/h');
  assert.equal(formatWind(0, 'metric'), '0 km/h');
  assert.equal(formatWind(14, 'imperial'), '9 mph');
  assert.equal(formatWind(100, 'imperial'), '62 mph');
  assert.equal(formatWind(0, 'imperial'), '0 mph');
  assert.doesNotMatch(formatWind(Number.NaN, 'metric'), /NaN|undefined/);
});

test('compassPoint snaps to eight points with 22.5 degree half-open sectors and wraps', () => {
  const table = [[0, 'N'], [22, 'N'], [22.5, 'NE'], [45, 'NE'], [67, 'NE'], [67.5, 'E'], [90, 'E'], [135, 'SE'], [180, 'S'], [225, 'SW'], [270, 'W'], [315, 'NW'], [337, 'NW'], [337.5, 'N'], [359.9, 'N'], [360, 'N'], [450, 'E'], [720, 'N'], [-45, 'NW'], [-10, 'N'], [-90, 'W']];
  for (const [degrees, point] of table) assert.equal(compassPoint(degrees), point, `${degrees}`);
  assert.equal(typeof compassPoint(Number.NaN), 'string');
  assert.doesNotMatch(compassPoint(Number.NaN), /NaN|undefined/);
});

test('uvLabel boundaries: Low <3, Moderate <6, High <8, Very high <11, Extreme', () => {
  const table = [[0, 'Low'], [2.9, 'Low'], [3, 'Moderate'], [5.9, 'Moderate'], [6, 'High'], [7.9, 'High'], [8, 'Very high'], [10.9, 'Very high'], [11, 'Extreme'], [14, 'Extreme']];
  for (const [uv, label] of table) assert.equal(uvLabel(uv), label, `${uv}`);
  assert.equal(typeof uvLabel(Number.NaN), 'string');
});

test('aqiLabel boundaries follow the US scale', () => {
  const table = [[0, 'Good'], [50, 'Good'], [51, 'Moderate'], [100, 'Moderate'], [101, 'Unhealthy for some'], [150, 'Unhealthy for some'], [151, 'Unhealthy'], [200, 'Unhealthy'], [201, 'Very unhealthy'], [300, 'Very unhealthy'], [301, 'Hazardous'], [500, 'Hazardous']];
  for (const [aqi, label] of table) assert.equal(aqiLabel(aqi), label, `${aqi}`);
});

// ------------------------------------------------------------------------------------------------ precip headline

const slots = (start, values) => values.map((precipMm, index) => {
  const total = start + index * 15;
  const day = Math.floor(total / 1440);
  const minutes = total % 1440;
  const pad = (n) => String(n).padStart(2, '0');
  return { time: `2026-12-${pad(7 + day)}T${pad(Math.floor(minutes / 60))}:${pad(minutes % 60)}`, precipMm };
});
const at = (h, m = 0) => h * 60 + m;
const NOW = '2026-12-07T14:15';

test('precipHeadline: dry hour', () => {
  assert.equal(precipHeadline(slots(at(14, 15), [0, 0, 0, 0]), NOW), 'No rain expected in the next hour');
  assert.equal(precipHeadline(slots(at(14, 15), [0, 0, 0, 0]), NOW, null), 'No rain expected in the next hour');
  assert.equal(precipHeadline(slots(at(14, 15), [0, 0, 0, 0]), NOW, 'rain'), 'No rain expected in the next hour');
  assert.equal(precipHeadline(slots(at(14, 15), [0, 0, 0, 0]), NOW, 'snow'), 'No snow expected in the next hour');
});

test('isWetMm: any measurable precipitation is wet; zero, negative and non-finite are not', () => {
  assert.equal(isWetMm(0.01), true);
  assert.equal(isWetMm(0.05), true);
  assert.equal(isWetMm(0.099), true, 'no 0.1 mm threshold any more');
  assert.equal(isWetMm(0.1), true);
  assert.equal(isWetMm(5), true);
  assert.equal(isWetMm(0), false);
  assert.equal(isWetMm(-0.5), false);
  assert.equal(isWetMm(Number.NaN), false);
  assert.equal(isWetMm(Number.POSITIVE_INFINITY), false);
  assert.equal(isWetMm(undefined), false);
});

test('precipHeadline: light drizzle (Tokyo, 0.05 mm x8) is wet, not "No rain expected"', () => {
  const tokyo = slots(at(14, 15), [0.05, 0.05, 0.05, 0.05, 0.05, 0.05, 0.05, 0.05]);
  assert.equal(precipHeadline(tokyo, NOW, 'drizzle'), 'Drizzle continuing for the next hour');
  assert.equal(precipHeadline(tokyo, NOW), 'Rain continuing for the next hour', 'kind defaults to rain');
  assert.equal(precipHeadline(tokyo, NOW, null), 'Rain continuing for the next hour');
  assert.equal(precipHeadline(tokyo, NOW, undefined), 'Rain continuing for the next hour');
});

test('precipHeadline: 0 vs 0.01 mm boundary', () => {
  assert.equal(precipHeadline(slots(at(14, 15), [0, 0, 0, 0]), NOW), 'No rain expected in the next hour');
  assert.equal(precipHeadline(slots(at(14, 15), [0.01, 0.01, 0.01, 0.01]), NOW), 'Rain continuing for the next hour');
  assert.equal(precipHeadline(slots(at(14, 15), [0, 0, 0.01, 0]), NOW), 'Rain starting in ~30 min');
  assert.equal(precipHeadline(slots(at(14, 15), [0.01, 0, 0, 0]), NOW), 'Rain stops in ~15 min');
});

test('precipHeadline: NaN or negative slots count as dry', () => {
  assert.equal(precipHeadline(slots(at(14, 15), [Number.NaN, Number.NaN, 0, 0]), NOW), 'No rain expected in the next hour');
  assert.equal(precipHeadline(slots(at(14, 15), [-1, -1, -1, -1]), NOW), 'No rain expected in the next hour');
  assert.equal(precipHeadline(slots(at(14, 15), [0.05, Number.NaN, 0.05, 0.05]), NOW, 'drizzle'), 'Drizzle stops in ~15 min');
});

test('precipHeadline: kind names the precipitation in stops / starting / continuing', () => {
  assert.equal(precipHeadline(slots(at(14, 15), [0.05, 0.05, 0, 0]), NOW, 'drizzle'), 'Drizzle stops in ~30 min');
  assert.equal(precipHeadline(slots(at(14, 15), [0, 0, 0.05, 0.05]), NOW, 'drizzle'), 'Drizzle starting in ~30 min');
  assert.equal(precipHeadline(slots(at(14, 15), [0.3, 0.3, 0.3, 0.3]), NOW, 'snow'), 'Snow continuing for the next hour');
  assert.equal(precipHeadline(slots(at(14, 15), [0.3, 0, 0, 0]), NOW, 'snow'), 'Snow stops in ~15 min');
  assert.equal(precipHeadline(slots(at(14, 15), [0, 0, 0, 0.3]), NOW, 'snow'), 'Snow starting in ~45 min');
  assert.equal(precipHeadline(slots(at(14, 15), [0.3, 0, 0, 0]), NOW, 'sleet'), 'Sleet stops in ~15 min');
  assert.equal(precipHeadline(slots(at(14, 15), [0.3, 0.3, 0.3, 0.3]), NOW, 'rain'), 'Rain continuing for the next hour');
  assert.equal(precipHeadline(slots(at(14, 15), [0.8, 0.5, 0, 0]), NOW, 'rain'), 'Rain stops in ~30 min');
});

test('precipHeadline: raining now and it stops within the hour', () => {
  assert.equal(precipHeadline(slots(at(14, 15), [0.8, 0.5, 0, 0]), NOW), 'Rain stops in ~30 min');
  assert.equal(precipHeadline(slots(at(14, 15), [0.8, 0, 0, 0]), NOW), 'Rain stops in ~15 min');
  assert.equal(precipHeadline(slots(at(14, 15), [0.8, 0.6, 0.4, 0]), NOW), 'Rain stops in ~45 min');
  assert.equal(precipHeadline(slots(at(14, 15), [0.1, 0, 0, 0]), NOW), 'Rain stops in ~15 min', '0.1 mm counts as wet');
});

test('precipHeadline: dry now and rain starts within the hour', () => {
  assert.equal(precipHeadline(slots(at(14, 15), [0, 0.3, 0.4, 0.4]), NOW), 'Rain starting in ~15 min');
  assert.equal(precipHeadline(slots(at(14, 15), [0, 0, 0.3, 0.4]), NOW), 'Rain starting in ~30 min');
  assert.equal(precipHeadline(slots(at(14, 15), [0, 0, 0, 0.1]), NOW), 'Rain starting in ~45 min');
  assert.equal(precipHeadline(slots(at(14, 15), [0, 0.3, 0, 0]), NOW), 'Rain starting in ~15 min', 'only the first transition is reported');
});

test('precipHeadline: rain for the whole hour', () => {
  assert.equal(precipHeadline(slots(at(14, 15), [0.4, 0.4, 0.4, 0.4]), NOW), 'Rain continuing for the next hour');
});

test('precipHeadline: a now that falls inside the first slot measures from now, and midnight rollover works', () => {
  assert.equal(precipHeadline(slots(at(14, 15), [0.8, 0.5, 0, 0]), '2026-12-07T14:20'), 'Rain stops in ~25 min');
  assert.equal(precipHeadline(slots(at(23, 45), [0, 0, 0.3, 0.3]), '2026-12-07T23:45'), 'Rain starting in ~30 min');
});

test('precipHeadline: no data gives no headline and never throws on junk', () => {
  assert.equal(precipHeadline([], NOW), '');
  for (const junk of [null, undefined, [{ time: 'nope', precipMm: 'x' }], [{ time: NOW, precipMm: Number.NaN }]]) {
    assert.equal(typeof precipHeadline(junk, NOW), 'string');
    assert.doesNotMatch(precipHeadline(junk, NOW), /NaN|undefined|null/);
  }
});

// ------------------------------------------------------------------------------------------------ sun tile

test('sunTile before sunrise shows the sunrise time and today\'s sunset as the detail', () => {
  const tile = sunTile('2026-12-07T05:30', '2026-12-07T07:46', '2026-12-07T16:18');
  assert.deepEqual(tile, { label: 'Sunrise', time: '7:46 AM', detail: 'Sunset 4:18 PM' });
});

test('sunTile during the day counts down to sunset', () => {
  const tile = sunTile('2026-12-07T14:13', '2026-12-07T07:46', '2026-12-07T16:18');
  assert.equal(tile.label, 'Sunset');
  assert.equal(tile.time, '4:18 PM');
  assert.equal(tile.detail, 'in 2 h 5 m');
  assert.equal(sunTile('2026-12-07T15:38', '2026-12-07T07:46', '2026-12-07T16:18').detail, 'in 40 m');
});

test('sunTile after sunset flips back to the sunrise tile', () => {
  const tile = sunTile('2026-12-07T19:00', '2026-12-07T07:46', '2026-12-07T16:18');
  assert.equal(tile.label, 'Sunrise');
  assert.equal(tile.time, '7:46 AM');
  assert.equal(tile.detail, 'Sunset 4:18 PM');
});

test('sunTile boundaries: at sunrise it is day, at sunset it is over', () => {
  assert.equal(sunTile('2026-12-07T07:45', '2026-12-07T07:46', '2026-12-07T16:18').label, 'Sunrise');
  assert.equal(sunTile('2026-12-07T07:46', '2026-12-07T07:46', '2026-12-07T16:18').label, 'Sunrise', 'strictly after sunrise is day');
  assert.equal(sunTile('2026-12-07T07:47', '2026-12-07T07:46', '2026-12-07T16:18').label, 'Sunset');
  assert.equal(sunTile('2026-12-07T16:18', '2026-12-07T07:46', '2026-12-07T16:18').label, 'Sunrise');
  assert.equal(sunTile('2026-12-07T16:17', '2026-12-07T07:46', '2026-12-07T16:18').label, 'Sunset');
});

test('sunTile never prints NaN for polar day or night inputs', () => {
  const tile = sunTile('2026-12-07T12:00', '', '');
  assert.doesNotMatch(JSON.stringify(tile), /NaN|undefined|null/);
});

// ------------------------------------------------------------------------------------------------ time

test('formatLocalTime reads the local clock straight from the ISO string, with minutes always shown', () => {
  assert.equal(formatLocalTime('2026-12-07T15:05'), '3:05 PM');
  assert.equal(formatLocalTime('2026-12-07T15:05:59'), '3:05 PM');
  assert.equal(formatLocalTime('2026-12-07T00:00'), '12:00 AM');
  assert.equal(formatLocalTime('2026-12-07T00:07'), '12:07 AM');
  assert.equal(formatLocalTime('2026-12-07T12:00'), '12:00 PM');
  assert.equal(formatLocalTime('2026-12-07T12:30'), '12:30 PM');
  assert.equal(formatLocalTime('2026-12-07T23:59'), '11:59 PM');
  assert.equal(formatLocalTime('2026-12-07T09:00'), '9:00 AM');
});

test('formatLocalTime ignores the process timezone and rejects bad input quietly', () => {
  const before = process.env.TZ;
  try {
    for (const tz of ['UTC', 'Pacific/Kiritimati', 'America/Los_Angeles']) {
      process.env.TZ = tz;
      assert.equal(formatLocalTime('2026-03-08T02:30'), '2:30 AM', `${tz} (nonexistent local time in some zones)`);
    }
  } finally {
    if (before === undefined) delete process.env.TZ; else process.env.TZ = before;
  }
  for (const junk of ['', 'garbage', '2026-12-07', '2026-12-07T25:00', '2026-12-07T10:61', null, undefined, 42]) {
    assert.equal(formatLocalTime(junk), '', String(junk));
  }
});

test('formatUpdated: just now, minutes, hours, and clock skew', () => {
  const now = 10_000_000_000;
  const ago = (ms) => formatUpdated(now - ms, now);
  assert.equal(ago(0), 'Updated just now');
  assert.equal(ago(59_000), 'Updated just now');
  assert.equal(ago(60_000), 'Updated 1 min ago');
  assert.equal(ago(89_000), 'Updated 1 min ago');
  assert.equal(ago(3 * 60_000), 'Updated 3 min ago');
  assert.equal(ago(59 * 60_000 + 59_000), 'Updated 59 min ago');
  assert.equal(ago(60 * 60_000), 'Updated 1 h ago');
  assert.equal(ago(2 * 3_600_000 + 1_000), 'Updated 2 h ago');
  assert.equal(formatUpdated(now + 120_000, now), 'Updated just now', 'a clock that ran backwards is just now');
  assert.doesNotMatch(formatUpdated(Number.NaN, now), /NaN|undefined/);
});

// ------------------------------------------------------------------------------------------------ state

const city = (n, over = {}) => ({
  id: `om:${1000 + n}`, name: `City ${n}`, admin1: `Region ${n}`, country: 'Country', countryCode: 'CC',
  latitude: 10 + n, longitude: 20 + n, timezone: 'Europe/Berlin', ...over
});
const state = (over = {}) => ({ version: 1, cities: [], defaultCityId: null, activeCityId: null, units: 'auto', lastTab: 'media', ...over });

test('the default state is the documented empty one and MAX_CITIES is 10', () => {
  assert.deepEqual(DEFAULT_WEATHER_STATE, { version: 1, cities: [], defaultCityId: null, activeCityId: null, units: 'auto', lastTab: 'media' });
  assert.equal(MAX_CITIES, 10);
});

test('parseWeatherState keeps a valid state exactly', () => {
  const value = state({ cities: [city(1), city(2), city(3, { admin1: null })], defaultCityId: 'om:1002', activeCityId: 'om:1003', units: 'imperial', lastTab: 'weather' });
  assert.deepEqual(parseWeatherState(structuredClone(value)), value);
});

test('parseWeatherState returns a default for garbage and never the shared default object by reference mutation', () => {
  for (const garbage of [null, undefined, 0, 1, 'x', true, [], [1, 2], {}, { version: 2 }, { version: '1' }, { cities: 'x' }]) {
    assert.deepEqual(parseWeatherState(garbage), DEFAULT_WEATHER_STATE, JSON.stringify(garbage));
  }
  const first = parseWeatherState(null);
  first.cities.push(city(1));
  assert.deepEqual(parseWeatherState(null).cities, [], 'mutating a result never corrupts later defaults');
  assert.deepEqual(DEFAULT_WEATHER_STATE.cities, []);
});

test('parseWeatherState caps cities at 10 keeping the first ten, in order', () => {
  const parsed = parseWeatherState(state({ cities: range(1, 14).map((n) => city(n)) }));
  assert.equal(parsed.cities.length, 10);
  assert.deepEqual(parsed.cities.map((c) => c.id), range(1, 10).map((n) => `om:${1000 + n}`));
});

test('parseWeatherState drops duplicate ids (first wins) and malformed cities', () => {
  const parsed = parseWeatherState(state({
    cities: [
      city(1), city(1, { name: 'Duplicate' }), city(2),
      { id: 'om:9' }, null, 'x', city(3, { latitude: Number.NaN }), city(4, { longitude: 181 }), city(5, { latitude: -91 }),
      city(6, { id: '' }), city(7, { name: '' }), city(8, { latitude: 'x' })
    ]
  }));
  assert.deepEqual(parsed.cities.map((c) => c.id), ['om:1001', 'om:1002']);
  assert.equal(parsed.cities[0].name, 'City 1');
});

test('parseWeatherState repairs bad units, lastTab and dangling ids', () => {
  assert.equal(parseWeatherState(state({ units: 'kelvin' })).units, 'auto');
  assert.equal(parseWeatherState(state({ units: null })).units, 'auto');
  assert.equal(parseWeatherState(state({ lastTab: 'news' })).lastTab, 'news');
  assert.equal(parseWeatherState(state({ lastTab: 'maps' })).lastTab, 'media');
  assert.equal(parseWeatherState(state({ lastTab: 7 })).lastTab, 'media');
  const dangling = parseWeatherState(state({ cities: [city(1)], defaultCityId: 'om:404', activeCityId: 'om:405' }));
  assert.equal(dangling.defaultCityId, null);
  assert.equal(dangling.activeCityId, null);
  const kept = parseWeatherState(state({ cities: [city(1)], defaultCityId: 'om:1001', activeCityId: 'om:1001' }));
  assert.equal(kept.defaultCityId, 'om:1001');
  assert.equal(kept.activeCityId, 'om:1001');
  assert.equal(parseWeatherState(state({ defaultCityId: 'om:1001' })).defaultCityId, null, 'no cities, so no default');
});

test('parseWeatherState does not mutate its input', () => {
  const input = state({ cities: range(1, 12).map((n) => city(n)), units: 'bogus' });
  const copy = structuredClone(input);
  parseWeatherState(input);
  assert.deepEqual(input, copy);
});

test('parseWeatherState keeps a valid radarSplit and omits the key when unset or invalid', () => {
  assert.equal(parseWeatherState(state({ radarSplit: 0.4 })).radarSplit, 0.4);
  assert.deepEqual(parseWeatherState(state({ radarSplit: 0.4, units: 'metric' })), state({ radarSplit: 0.4, units: 'metric' }));
  for (const bad of [undefined, null, 0, 1, -0.2, 1.5, Number.NaN, Number.POSITIVE_INFINITY, '0.5', true, [0.5], {}]) {
    const parsed = parseWeatherState(state({ radarSplit: bad }));
    assert.equal('radarSplit' in parsed, false, `${String(bad)} is dropped, not nulled`);
    assert.deepEqual(parsed, state(), 'the rest of the settings is untouched');
  }
  assert.equal('radarSplit' in parseWeatherState(state()), false, 'a legacy six-key state has no radarSplit');
});

test('radarSplit is validated by parseRadarSplit and set or cleared by withRadarSplit without touching other fields', () => {
  assert.equal(parseRadarSplit(0.25), 0.25);
  assert.equal(parseRadarSplit(0), null);
  assert.equal(parseRadarSplit(1), null);
  assert.equal(parseRadarSplit('0.5'), null);
  const base = state({ cities: [city(1)], activeCityId: 'om:1001', units: 'imperial', lastTab: 'weather' });
  const set = withRadarSplit(base, 0.6);
  assert.deepEqual(set, { ...base, radarSplit: 0.6 });
  assert.deepEqual(parseWeatherState(JSON.parse(JSON.stringify(set))), set, 'serialize/parse round trip');
  assert.deepEqual(withRadarSplit(set, null), base, 'clearing drops the key');
  assert.deepEqual(withRadarSplit(set, 1.2), base, 'an invalid share clears rather than stores');
  assert.equal('radarSplit' in base, false, 'the input is not mutated');
  // Writers spread the state, so the share survives city, unit and tab changes.
  const afterUnits = parseWeatherState({ ...set, units: 'metric' });
  assert.equal(afterUnits.radarSplit, 0.6);
  assert.equal(parseWeatherState({ ...set, lastTab: 'media', activeCityId: null }).radarSplit, 0.6);
});

test('cityLabel joins name, region and country and skips blanks', () => {
  assert.equal(cityLabel(city(1, { name: 'Seattle', admin1: 'Washington', country: 'United States' })), 'Seattle, Washington, United States');
  assert.equal(cityLabel(city(1, { name: 'Monaco', admin1: null, country: 'Monaco' })), 'Monaco, Monaco');
  assert.equal(cityLabel(city(1, { name: 'Paris', admin1: '', country: 'France' })), 'Paris, France');
  assert.equal(cityLabel(city(1, { name: 'Paris', admin1: '   ', country: 'France' })), 'Paris, France');
});
