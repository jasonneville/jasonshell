// Graph metrics of the Weather tab (RED until src/features/island/weatherMetrics.ts exists). Pure: no DOM, no IPC, no clock.
//
// Contract (every name is exported from weatherMetrics.ts; `hours` is the reader's ForecastHour[] = the next 24 hours, `units`
// 'metric' | 'imperial'; mirrors the mockup METRICS table minus radar and map):
//   METRIC_IDS                      ['temp','precip','wind','uv','hum','aqi','cloud'] in carousel order
//   availableMetrics(hours)         METRIC_IDS without 'aqi' when every hour's aqi is null (the others are always present)
//   metricInfo(id)                  { id, label, short, kind: 'line'|'bars'|'wind'|'area', thresholds: [number, string][] }
//   metricSeries(id, hours, units)  one number | null per hour (null = no reading, drawn as a gap)
//   metricDomain(id, hours, units)  [min, max] of the y axis
//   metricRead(id, hours, i, units) readout of hour i ("20° · Feels 18° · Rain")
//   metricSummary(id, hours, units) one line for "Next 24 h: ..." and the graph's accessible name
// Imperial: temperatures in °F, wind in mph, precipitation amount in inches (mm / 25.4, two decimals, "in"; summary one decimal).
import assert from 'node:assert/strict';
import test from 'node:test';
import {
  METRIC_IDS,
  availableMetrics,
  metricDomain,
  metricInfo,
  metricRead,
  metricSeries,
  metricSummary
} from '../dist-tests/features/island/weatherMetrics.js';

// The shape of tests/support/weatherFixtures.ts forecastFor().hourly after readForecast (same formulas, 24 hours).
const TEMPS = [20, 21, 21, 20, 19, 18, 17, 16, 15, 14, 14, 13, 13, 12, 12, 12, 11, 11, 11, 10, 10, 10, 10, 10];
const makeHours = (over = () => ({})) => TEMPS.map((tempC, index) => ({
  time: `2026-12-07T${String((14 + index) % 24).padStart(2, '0')}:00`, tempC, weatherCode: index < 3 ? 61 : 3, precipProb: index < 3 ? 70 : 10,
  feelsC: tempC - 2, isDay: index < 3,
  precipMm: index === 1 ? 2.4 : index === 0 ? 0.8 : 0,
  windKmh: 14 + (index % 6), gustKmh: 24 + (index % 6), windDirDeg: (225 + index * 10) % 360,
  uv: Math.max(0, 4 - Math.abs(index - 2)),
  humidity: index === 5 ? null : 55 + (index % 10),
  cloud: index === 5 ? null : (index * 4) % 101,
  aqi: 41 + index,
  ...over(index)
}));
const hours = makeHours();
const noAqi = makeHours(() => ({ aqi: null }));
const text = (value) => String(value);
const clean = (value) => assert.doesNotMatch(text(value), /NaN|undefined|null|Infinity/, text(value));

// ------------------------------------------------------------------------------------------------ catalogue

test('the carousel order is temp, precip, wind, uv, hum, aqi, cloud and radar / map do not exist', () => {
  assert.deepEqual([...METRIC_IDS], ['temp', 'precip', 'wind', 'uv', 'hum', 'aqi', 'cloud']);
  for (const id of ['radar', 'map']) assert.equal(METRIC_IDS.includes(id), false);
});

test('metricInfo: labels, short labels, chart kinds and thresholds', () => {
  const expected = {
    temp: ['Temperature', 'Temp', 'line'], precip: ['Precipitation', 'Precip', 'bars'], wind: ['Wind', 'Wind', 'wind'],
    uv: ['UV index', 'UV', 'bars'], hum: ['Humidity', 'Humidity', 'line'], aqi: ['Air quality', 'AQI', 'bars'], cloud: ['Cloud cover', 'Cloud', 'area']
  };
  for (const [id, [label, short, kind]] of Object.entries(expected)) {
    const info = metricInfo(id);
    assert.equal(info.id, id);
    assert.equal(info.label, label, id);
    assert.equal(info.short, short, id);
    assert.equal(info.kind, kind, id);
  }
  assert.deepEqual(metricInfo('uv').thresholds, [[3, 'Moderate'], [6, 'High'], [8, 'Very high']]);
  assert.deepEqual(metricInfo('aqi').thresholds, [[50, 'Moderate'], [100, 'Unhealthy (sens.)']]);
  for (const id of ['temp', 'precip', 'wind', 'hum', 'cloud']) assert.deepEqual(metricInfo(id).thresholds ?? [], [], id);
});

test('availableMetrics: air quality is hidden only when every hour has no aqi', () => {
  assert.deepEqual(availableMetrics(hours), ['temp', 'precip', 'wind', 'uv', 'hum', 'aqi', 'cloud']);
  assert.deepEqual(availableMetrics(noAqi), ['temp', 'precip', 'wind', 'uv', 'hum', 'cloud']);
  const one = makeHours((index) => ({ aqi: index === 9 ? 55 : null }));
  assert.ok(availableMetrics(one).includes('aqi'), 'a single reading keeps the metric');
  assert.deepEqual(availableMetrics([]).includes('aqi'), false);
});

// ------------------------------------------------------------------------------------------------ series and domains

test('metricSeries: 24 values, null stays null (humidity and cloud gap at hour 5)', () => {
  for (const id of METRIC_IDS) assert.equal(metricSeries(id, hours, 'metric').length, 24, id);
  assert.deepEqual(metricSeries('temp', hours, 'metric').slice(0, 3), [20, 21, 21]);
  assert.deepEqual(metricSeries('precip', hours, 'metric').slice(0, 4), [70, 70, 70, 10]);
  assert.deepEqual(metricSeries('wind', hours, 'metric').slice(0, 3), [14, 15, 16]);
  const humidity = metricSeries('hum', hours, 'metric');
  assert.equal(humidity[5], null);
  assert.equal(humidity[4], 59);
  assert.equal(metricSeries('cloud', hours, 'metric')[5], null);
  assert.equal(metricSeries('aqi', noAqi, 'metric').every((value) => value === null), true);
});

test('metricSeries imperial: temperatures are Fahrenheit, null stays null', () => {
  assert.deepEqual(metricSeries('temp', hours, 'imperial').slice(0, 2), [68, 69.8]);
  assert.equal(metricSeries('hum', hours, 'imperial')[5], null);
});

test('metricDomain: fixed 0..100 for precip, humidity and cloud, 0..11 for UV, 0..max gust + 4 for wind', () => {
  assert.deepEqual(metricDomain('precip', hours, 'metric'), [0, 100]);
  assert.deepEqual(metricDomain('hum', hours, 'metric'), [0, 100]);
  assert.deepEqual(metricDomain('cloud', hours, 'metric'), [0, 100]);
  assert.deepEqual(metricDomain('uv', hours, 'metric'), [0, 11]);
  assert.deepEqual(metricDomain('wind', hours, 'metric'), [0, 33], 'gusts reach 29');
});

test('metricDomain: temperature pads the extremes by one degree', () => {
  assert.deepEqual(metricDomain('temp', hours, 'metric'), [9, 22]);
});

test('metricDomain: air quality is 0..max(100, peak + 10)', () => {
  assert.deepEqual(metricDomain('aqi', hours, 'metric'), [0, 100], 'peak 64');
  const smoky = makeHours((index) => ({ aqi: 120 + index }));
  assert.deepEqual(metricDomain('aqi', smoky, 'metric'), [0, 153], 'peak 143');
});

// ------------------------------------------------------------------------------------------------ read: metric

test('temperature read: temp, feels like and the condition', () => {
  assert.equal(metricRead('temp', hours, 0, 'metric'), '20° · Feels 18° · Rain');
  assert.equal(metricRead('temp', hours, 3, 'metric'), '20° · Feels 18° · Cloudy');
  assert.equal(metricRead('temp', hours, 23, 'metric'), '10° · Feels 8° · Cloudy');
});

test('precipitation read: chance and amount, e.g. "70% chance · 2.4 mm"', () => {
  assert.equal(metricRead('precip', hours, 1, 'metric'), '70% chance · 2.4 mm');
  assert.equal(metricRead('precip', hours, 0, 'metric'), '70% chance · 0.8 mm');
  assert.equal(metricRead('precip', hours, 3, 'metric'), '10% chance · 0.0 mm');
});

test('wind read: speed, gusts and the compass point the wind comes from', () => {
  assert.equal(metricRead('wind', hours, 0, 'metric'), '14 km/h · gusts 24 · from SW');
  assert.equal(metricRead('wind', hours, 3, 'metric'), '17 km/h · gusts 27 · from W');
});

test('UV read: the rounded index and its category', () => {
  assert.equal(metricRead('uv', hours, 0, 'metric'), 'UV 2 · Low');
  assert.equal(metricRead('uv', hours, 2, 'metric'), 'UV 4 · Moderate');
});

test('humidity read: whole percent, and "unavailable" (not NaN) for the hour without a reading', () => {
  assert.equal(metricRead('hum', hours, 1, 'metric'), '56% relative humidity');
  assert.match(metricRead('hum', hours, 5, 'metric'), /unavailable/i);
  clean(metricRead('hum', hours, 5, 'metric'));
});

test('air quality read: US AQI and its category; unavailable for a null hour', () => {
  assert.equal(metricRead('aqi', hours, 1, 'metric'), 'US AQI 42 · Good');
  const mixed = makeHours((index) => ({ aqi: index === 2 ? 120 : index === 3 ? null : 41 }));
  assert.equal(metricRead('aqi', mixed, 2, 'metric'), 'US AQI 120 · Unhealthy for some');
  assert.match(metricRead('aqi', mixed, 3, 'metric'), /unavailable/i);
  clean(metricRead('aqi', mixed, 3, 'metric'));
});

test('cloud read: whole percent; unavailable for the gap', () => {
  assert.equal(metricRead('cloud', hours, 1, 'metric'), '4% cloud cover');
  assert.match(metricRead('cloud', hours, 5, 'metric'), /unavailable/i);
});

// ------------------------------------------------------------------------------------------------ read: imperial

test('imperial reads: °F, mph and inches', () => {
  assert.equal(metricRead('temp', hours, 0, 'imperial'), '68° · Feels 64° · Rain');
  assert.equal(metricRead('wind', hours, 0, 'imperial'), '9 mph · gusts 15 · from SW');
  assert.equal(metricRead('precip', hours, 1, 'imperial'), '70% chance · 0.09 in');
  assert.equal(metricRead('precip', hours, 3, 'imperial'), '10% chance · 0.00 in');
  assert.equal(metricRead('hum', hours, 1, 'imperial'), '56% relative humidity', 'unit-free metrics do not change');
  assert.equal(metricRead('uv', hours, 2, 'imperial'), 'UV 4 · Moderate');
});

// ------------------------------------------------------------------------------------------------ summaries

test('summaries, metric', () => {
  assert.equal(metricSummary('temp', hours, 'metric'), 'from 20° now, high 21°, low 10°');
  assert.equal(metricSummary('precip', hours, 'metric'), 'chance peaks 70%, about 3 mm in total');
  assert.equal(metricSummary('wind', hours, 'metric'), 'wind up to 19 km/h, gusts to 29');
  assert.equal(metricSummary('uv', hours, 'metric'), 'UV peaks 4, Moderate');
  assert.equal(metricSummary('hum', hours, 'metric'), 'humidity 55 to 64%');
  assert.equal(metricSummary('aqi', hours, 'metric'), 'US AQI up to 64');
  assert.equal(metricSummary('cloud', hours, 'metric'), 'cloud 0 to 92%');
});

test('summaries, imperial', () => {
  assert.equal(metricSummary('temp', hours, 'imperial'), 'from 68° now, high 70°, low 50°');
  assert.equal(metricSummary('wind', hours, 'imperial'), 'wind up to 12 mph, gusts to 18');
  assert.match(metricSummary('precip', hours, 'imperial'), /^chance peaks 70%, about 0\.1 in/);
  assert.equal(metricSummary('hum', hours, 'imperial'), 'humidity 55 to 64%');
});

test('summaries ignore null readings (humidity and cloud gaps) and never print NaN', () => {
  const sparse = makeHours((index) => ({ humidity: index % 2 ? null : 60, cloud: index === 0 ? 10 : null }));
  assert.equal(metricSummary('hum', sparse, 'metric'), 'humidity 60 to 60%');
  assert.equal(metricSummary('cloud', sparse, 'metric'), 'cloud 10 to 10%');
});

test('all-null series produce readable text, never NaN, undefined or Infinity', () => {
  const bare = makeHours(() => ({ humidity: null, cloud: null, aqi: null }));
  for (const id of METRIC_IDS) {
    clean(metricSummary(id, bare, 'metric'));
    clean(metricRead(id, bare, 4, 'metric'));
    const [low, high] = metricDomain(id, bare, 'metric');
    assert.ok(Number.isFinite(low) && Number.isFinite(high) && high > low, `${id} domain ${low}..${high}`);
  }
});

test('an empty hour list and an out-of-range index never throw', () => {
  for (const id of METRIC_IDS) {
    assert.doesNotThrow(() => metricSummary(id, [], 'metric'), id);
    assert.doesNotThrow(() => metricRead(id, [], 0, 'metric'), id);
    assert.doesNotThrow(() => metricRead(id, hours, 99, 'metric'), id);
    assert.doesNotThrow(() => metricRead(id, hours, -1, 'metric'), id);
    assert.deepEqual(metricSeries(id, [], 'metric'), [], id);
    clean(metricSummary(id, [], 'metric'));
  }
});
