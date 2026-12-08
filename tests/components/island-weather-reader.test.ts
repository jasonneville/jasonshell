import { describe, expect, it } from 'vitest';
import { readForecast } from '../../src/components/island/weatherView';
import { forecastFor } from '../support/weatherFixtures';

// The defensive reader for the weather_forecast wire result: new graph fields, defaults, never rejects over optional data.
const read = (mutate?: (wire: ReturnType<typeof forecastFor>) => void) => {
  const wire = forecastFor();
  mutate?.(wire);
  return readForecast(wire);
};

describe('readForecast v4 fields', () => {
  it('reads seven days with the peak precipitation chance and every hourly field', () => {
    const forecast = read()!;
    expect(forecast.daily).toHaveLength(7);
    expect(forecast.daily.map((day) => day.precipProbMax)).toEqual([90, 40, 0, 10, 80, 100, null]);
    const hour = forecast.hourly[1];
    expect(hour).toMatchObject({ feelsC: 19, isDay: expect.any(Boolean), precipMm: 2.4, windKmh: 15, gustKmh: 25, windDirDeg: 235, uv: 3, humidity: 56, cloud: 4, aqi: 42 });
    expect(forecast.hourly.some((h) => h.isDay) && forecast.hourly.some((h) => !h.isDay)).toBe(true);
  });

  it('keeps a null humidity, cloud and aqi as null', () => {
    const forecast = read()!;
    expect(forecast.hourly[5].humidity).toBeNull();
    expect(forecast.hourly[5].cloud).toBeNull();
    const none = readForecast(forecastFor({ aqi: null }))!;
    expect(none.aqi).toBeNull();
    expect(none.hourly.every((h) => h.aqi === null)).toBe(true);
  });

  it('defaults absent or non-finite optional hourly fields without rejecting the forecast', () => {
    const forecast = read((wire) => {
      const hour = wire.hourly[0] as Record<string, unknown>;
      for (const key of ['feelsC', 'isDay', 'precipMm', 'windKmh', 'gustKmh', 'windDirDeg', 'uv', 'humidity', 'cloud', 'aqi']) delete hour[key];
      Object.assign(wire.hourly[1], { feelsC: Number.NaN, windKmh: 'x', gustKmh: Number.POSITIVE_INFINITY, humidity: Number.NaN, cloud: 'x', aqi: Number.NaN, precipMm: null, isDay: 'yes' });
    })!;
    expect(forecast).not.toBeNull();
    expect(forecast.hourly).toHaveLength(24);
    const bare = forecast.hourly[0];
    expect(bare).toMatchObject({ feelsC: bare.tempC, isDay: true, precipMm: 0, windKmh: 0, gustKmh: 0, windDirDeg: 0, uv: 0, humidity: null, cloud: null, aqi: null });
    const junk = forecast.hourly[1];
    expect(junk).toMatchObject({ feelsC: junk.tempC, isDay: true, precipMm: 0, windKmh: 0, gustKmh: 0, humidity: null, cloud: null, aqi: null });
  });

  it('gust defaults to the wind speed and a missing precipProb stays out of the way', () => {
    const forecast = read((wire) => {
      const hour = wire.hourly[2] as Record<string, unknown>;
      delete hour.gustKmh;
      hour.windKmh = 30;
    })!;
    expect(forecast.hourly[2].gustKmh).toBe(30);
  });

  it('treats a missing or bad daily precipProbMax as null and keeps the day', () => {
    const forecast = read((wire) => {
      delete (wire.daily[0] as Record<string, unknown>).precipProbMax;
      Object.assign(wire.daily[1], { precipProbMax: Number.NaN });
      Object.assign(wire.daily[2], { precipProbMax: 'x' });
    })!;
    expect(forecast.daily).toHaveLength(7);
    expect(forecast.daily.slice(0, 3).map((day) => day.precipProbMax)).toEqual([null, null, null]);
  });

  it('still rejects shapes that are not a forecast', () => {
    expect(readForecast(null)).toBeNull();
    expect(readForecast({})).toBeNull();
    expect(read((wire) => { wire.daily.length = 0; })).toBeNull();
  });
});
