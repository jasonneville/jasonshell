// Forecast variants for clock changes. On a DST fall-back day the city's local hour string repeats ("01:00" twice), so a
// renderer that keys hour rows by the local time string would see duplicate keys. No test-runner imports.
import { forecastFor, type ForecastOptions } from './weatherFixtures';

/** A forecast whose hourly[`at`] repeats the local time string of hourly[`at - 1`] (the repeated fall-back hour). */
export function forecastWithRepeatedHour(at = 3, options: ForecastOptions = {}) {
  const wire = forecastFor(options);
  wire.hourly[at].time = wire.hourly[at - 1].time;
  return wire;
}
