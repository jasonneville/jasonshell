// Pure helpers for the top-bar island pill and its panel: resting state, the CPU/memory alert (with the pill's hysteresis
// and takeover), the pill's glance words and accessible name, and the ring text. No DOM, no feed access:
// TopBarIslandPill.svelte and IslandPanelSurface.svelte own those.
import type { MediaSession } from '../../ipc/bindings.js';
import type { IslandTab } from './carousel.js';
import { newsGlanceSay, newsGlanceText, parseNewsGlance, type NewsGlance } from './newsFormat.js';
import { conditionFromCode, conditionLabel, formatTemp, resolveUnits, tempValue, type Units } from './weatherModel.js';

/** CPU or memory at or above this whole percent turns the pill and the panel ring into an alert. */
export const ISLAND_ALERT_THRESHOLD = 85;

export type IslandPillState = 'idle' | 'playing' | 'paused';
export type IslandAlert = 'cpu' | 'memory' | 'both';

const isMetric = (value: number | null | undefined): value is number => typeof value === 'number' && !Number.isNaN(value);
const alerting = (value: number | null | undefined): boolean => isMetric(value) && value >= ISLAND_ALERT_THRESHOLD;

/** No session is idle; only `playing` animates; every other status reads as paused. */
export function islandPillState(session: MediaSession | null): IslandPillState {
  if (!session) return 'idle';
  return session.status === 'playing' ? 'playing' : 'paused';
}

/** Which metric is at or above the threshold; unavailable and NaN values never alert. */
export function islandAlert(cpuPercent: number | null, memoryPercent: number | null): IslandAlert | null {
  const cpu = alerting(cpuPercent);
  const memory = alerting(memoryPercent);
  if (cpu && memory) return 'both';
  if (cpu) return 'cpu';
  if (memory) return 'memory';
  return null;
}

const wholePercent = (value: number): number => Math.min(100, Math.max(0, Math.round(value)));

/** "Song by Artist", else the title, else the app name. */
function trackName(session: MediaSession): string {
  const title = session.title.trim();
  const artist = session.artist.trim();
  if (!title) return session.appName.trim();
  return artist ? `${title} by ${artist}` : title;
}

/** Whole percent ("23%", clamped to 0..100) or the unavailable dash. */
export function ringPercentText(value: number | null): string {
  return isMetric(value) ? `${wholePercent(value)}%` : '—';
}

/** The ring's filled fraction, 0..1 (0 while unavailable). */
export function ringFraction(value: number | null): number {
  return isMetric(value) ? wholePercent(value) / 100 : 0;
}

export interface IslandMetrics {
  cpuPercent: number | null;
  memoryPercent: number | null;
}

const metricOf = (value: unknown): number | null =>
  typeof value === 'number' && Number.isFinite(value) && value >= 0 && value <= 100 ? value : null;

/**
 * CPU and memory from a `system-status` payload, each read on its own: a missing, mistyped or out-of-range metric is
 * unavailable (null) without hiding the other one. Null for a payload that is not an object.
 */
export function parseIslandMetrics(value: unknown): IslandMetrics | null {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return null;
  const record = value as Record<string, unknown>;
  return { cpuPercent: metricOf(record.cpuPercent), memoryPercent: metricOf(record.memoryPercent) };
}

// ------------------------------------------------------------------------------------------------ pill alert track

/** An armed alert clears only once its reading falls below this (hysteresis: 80..84 keeps it). */
export const ISLAND_ALERT_REARM = 80;
/** How long a newly armed alert takes over the pill's glance. */
export const ISLAND_TAKEOVER_MS = 4000;

export interface IslandAlertTrack {
  cpu: boolean;
  memory: boolean;
  /** End of the current takeover (ms), or null when none ever started. */
  takeoverUntilMs: number | null;
}

export const INITIAL_ALERT_TRACK: IslandAlertTrack = Object.freeze({ cpu: false, memory: false, takeoverUntilMs: null }) as IslandAlertTrack;

/** Arms at 85, disarms only below 80; an unavailable reading never arms and clears an armed kind. */
function armed(was: boolean, value: number | null): boolean {
  if (!isMetric(value)) return false;
  return was ? value >= ISLAND_ALERT_REARM : value >= ISLAND_ALERT_THRESHOLD;
}

/** The next alert track. A kind newly arming starts a 4 s takeover; staying armed keeps the old deadline. Pure. */
export function nextAlertTrack(prev: IslandAlertTrack, cpu: number | null, memory: number | null, nowMs: number): IslandAlertTrack {
  const nextCpu = armed(prev.cpu, cpu);
  const nextMemory = armed(prev.memory, memory);
  const newlyArmed = (nextCpu && !prev.cpu) || (nextMemory && !prev.memory);
  return { cpu: nextCpu, memory: nextMemory, takeoverUntilMs: newlyArmed ? nowMs + ISLAND_TAKEOVER_MS : prev.takeoverUntilMs };
}

export function trackAlert(track: IslandAlertTrack): IslandAlert | null {
  if (track.cpu && track.memory) return 'both';
  if (track.cpu) return 'cpu';
  if (track.memory) return 'memory';
  return null;
}

/** True while an alert exists and the takeover deadline has not passed. */
export function takeoverActive(track: IslandAlertTrack, nowMs: number): boolean {
  return trackAlert(track) !== null && track.takeoverUntilMs !== null && nowMs < track.takeoverUntilMs;
}

/** The takeover's words; never a number. */
export function islandAlertText(alert: IslandAlert): string {
  if (alert === 'cpu') return 'CPU high';
  if (alert === 'memory') return 'Memory high';
  return 'High';
}

// ------------------------------------------------------------------------------------------------ pill glance

/** The `weather` object of an `island-glance` frame (Rust shapes it; still read defensively). */
export interface IslandGlanceWeatherLike {
  cityName?: unknown;
  tempC?: unknown;
  weatherCode?: unknown;
  isDay?: unknown;
  fetchedAtMs?: unknown;
}

export interface IslandGlanceContext {
  session: MediaSession | null;
  hasCity: boolean;
  weather: IslandGlanceWeatherLike | null;
  /** The last fetched News feed's top story (never fetched for the glance); absent or null reads "Top stories". */
  news?: NewsGlance | null;
  /** Already resolved (`auto` is decided by the caller with `resolveUnits`). */
  units: Units;
}

export interface IslandWeatherReading {
  tempC: number;
  weatherCode: number | null;
  isDay: boolean;
}

/** A usable reading (finite temperature) or null; a bad code reads as cloudy, a bad isDay as day. */
export function weatherReading(weather: IslandGlanceWeatherLike | null | undefined): IslandWeatherReading | null {
  if (typeof weather !== 'object' || weather === null) return null;
  const { tempC, weatherCode, isDay } = weather;
  if (typeof tempC !== 'number' || !Number.isFinite(tempC) || Math.abs(tempC) > 200) return null;
  return {
    tempC,
    weatherCode: typeof weatherCode === 'number' && Number.isInteger(weatherCode) ? weatherCode : null,
    isDay: typeof isDay === 'boolean' ? isDay : true
  };
}

const weatherWord = (reading: IslandWeatherReading) => conditionLabel(conditionFromCode(reading.weatherCode), reading.isDay);

/** What the glance says, for the accessible name and the live region. */
export function islandGlanceSay(page: IslandTab, ctx: IslandGlanceContext): string {
  if (page === 'news') return newsGlanceSay(ctx.news);
  if (page === 'weather') {
    if (!ctx.hasCity) return 'Add a city';
    const reading = weatherReading(ctx.weather);
    if (!reading) return 'Unavailable';
    return `${tempValue(reading.tempC, ctx.units)} degrees, ${weatherWord(reading).toLowerCase()}`;
  }
  const session = ctx.session;
  if (!session) return 'Nothing playing';
  const track = trackName(session);
  const lead = islandPillState(session) === 'playing' ? 'Playing' : 'Paused';
  return track ? `${lead} ${track}` : lead;
}

export interface IslandGlanceText {
  /** Full tier: the main words ("Song", "18°"). */
  main: string;
  /** Full tier: the quieter words ("Artist", "Cloudy"); empty when none. */
  secondary: string;
  /** Leading quiet word ("Paused"), empty when none. */
  prefix: string;
  /** Compact tier: the short value ("18°"), empty when the page has none. */
  short: string;
}

/** The visible glance pieces of a page. Never a percentage, NaN or undefined. */
export function islandGlanceText(page: IslandTab, ctx: IslandGlanceContext): IslandGlanceText {
  if (page === 'news') return newsGlanceText(ctx.news);
  if (page === 'weather') {
    if (!ctx.hasCity) return { main: '', secondary: 'Add a city', prefix: '', short: '' };
    const reading = weatherReading(ctx.weather);
    if (!reading) return { main: '', secondary: 'Unavailable', prefix: '', short: '' };
    const temp = formatTemp(reading.tempC, ctx.units);
    return { main: temp, secondary: weatherWord(reading), prefix: '', short: temp };
  }
  const session = ctx.session;
  if (!session) return { main: '', secondary: 'Nothing playing', prefix: '', short: '' };
  const title = session.title.trim();
  const artist = session.artist.trim();
  return {
    main: title || session.appName.trim(),
    secondary: title ? artist : '',
    prefix: islandPillState(session) === 'playing' ? '' : 'Paused',
    short: ''
  };
}

const PAGE_TITLES: Record<IslandTab, string> = { media: 'Media', weather: 'Weather', news: 'News' };

const position = (page: IslandTab, pages: readonly IslandTab[]) => `${PAGE_TITLES[page] ?? 'Media'}, ${Math.max(0, pages.indexOf(page)) + 1} of ${pages.length}`;

/** The live-region line for a user page step: "Weather, 2 of 2: 18 degrees, cloudy". */
export function islandPageAnnouncement(page: IslandTab, pages: readonly IslandTab[], say: string): string {
  return `${position(page, pages)}: ${say}`;
}

const ALERT_SAY: Record<IslandAlert, string> = { cpu: 'CPU high', memory: 'memory high', both: 'CPU and memory high' };

/**
 * "Media, 1 of 2: Playing Song by Artist. Opens the island hub." with an optional " Alert: CPU high." before the hint.
 * Never a percentage: the exact readings live in the panel rings.
 */
export function islandAriaLabel({ page, pages, say, alert }: { page: IslandTab; pages: readonly IslandTab[]; say: string; alert: IslandAlert | null }): string {
  const warning = alert ? ` Alert: ${ALERT_SAY[alert]}.` : '';
  return `${islandPageAnnouncement(page, pages, say)}.${warning} Opens the island hub.`;
}

/** A shared Media page while nothing plays rests on Weather; every other page shows as shared. */
export function restingPage(shared: IslandTab, sessionIdle: boolean): IslandTab {
  return shared === 'media' && sessionIdle ? 'weather' : shared;
}

// ------------------------------------------------------------------------------------------------ island-glance frame

export interface IslandGlanceFrame {
  page: IslandTab | null;
  units: Units;
  hasCity: boolean;
  weather: IslandGlanceWeatherLike | null;
  /** The cached top story, or null (no feed yet). */
  news: NewsGlance | null;
}

/** Reads an `island-glance` payload defensively: a bad page is null (keep the last one), bad units resolve as `auto`. */
export function parseIslandGlance(value: unknown, locale: string): IslandGlanceFrame | null {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return null;
  const record = value as Record<string, unknown>;
  const page = record.page === 'media' || record.page === 'weather' || record.page === 'news' ? record.page : null;
  const pref = record.units === 'metric' || record.units === 'imperial' ? record.units : 'auto';
  const weather = typeof record.weather === 'object' && record.weather !== null && !Array.isArray(record.weather)
    ? (record.weather as IslandGlanceWeatherLike) : null;
  return { page, units: resolveUnits(pref, locale), hasCity: record.hasCity === true, weather, news: parseNewsGlance(record.news) };
}
