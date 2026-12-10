/**
 * Text helpers of the island News tab: age text, reason text, accessible names and the pill glance. Pure: callers pass
 * the time in. Never returns `NaN` or `undefined`.
 */
import { storyMs, topicLabel, type NewsStory } from './newsModel.js';
import type { NewsReason } from './newsRank.js';

/** The pill's resting words when no feed has been fetched yet. */
export const NEWS_GLANCE_FALLBACK = 'Top stories';

/** "just now", "5 min ago", "2 h ago", "3 d ago". A future or invalid time reads "just now". */
export function ageText(publishedMs: number, nowMs: number): string {
  const elapsed = nowMs - publishedMs;
  if (!Number.isFinite(elapsed) || elapsed < 60_000) return 'just now';
  if (elapsed < 3_600_000) return `${Math.floor(elapsed / 60_000)} min ago`;
  if (elapsed < 86_400_000) return `${Math.floor(elapsed / 3_600_000)} h ago`;
  return `${Math.floor(elapsed / 86_400_000)} d ago`;
}

/** "You follow Tech", "Because you read Space", "New for you". */
export function reasonText(reason: NewsReason | null | undefined): string {
  if (!reason) return '';
  if (reason.kind === 'new') return 'New for you';
  const topic = topicLabel(reason.topic);
  if (!topic) return '';
  return reason.kind === 'follow' ? `You follow ${topic}` : `Because you read ${topic}`;
}

/** "Updated 12:40" style text from the fetch time, in the given locale. */
export function updatedText(fetchedAtMs: number, locale?: string): string {
  if (!Number.isFinite(fetchedAtMs) || fetchedAtMs <= 0) return '';
  return `Updated ${clockText(fetchedAtMs, locale)}`;
}

/** "12:40" (locale 12 or 24 hour clock). */
export function clockText(ms: number, locale?: string): string {
  if (!Number.isFinite(ms)) return '';
  return new Date(ms).toLocaleTimeString(locale, { hour: 'numeric', minute: '2-digit' });
}

/** The offline banner: "You're offline. Showing stories saved at 12:40." */
export function offlineBannerText(fetchedAtMs: number, locale?: string): string {
  const at = clockText(fetchedAtMs, locale);
  return at ? `You're offline. Showing stories saved at ${at}.` : "You're offline. Showing saved stories.";
}

const clean = (text: string) => (typeof text === 'string' ? text.trim() : '');

/** The row hit button's name: "{headline}. {outlet}, {age}", with ". Read" appended when read. */
export function rowAriaName(story: Pick<NewsStory, 'title' | 'outletName' | 'publishedMs'>, nowMs: number, read = false): string {
  const title = clean(story.title).replace(/[.]+$/, '');
  return `${title}. ${clean(story.outletName)}, ${ageText(storyMs(story), nowMs)}${read ? '. Read' : ''}`;
}

/** The ⋮ button's name. */
export const menuAriaName = (title: string): string => `More options for: ${clean(title)}`;

/** The cluster section's name. */
export const clusterAriaName = (leadTitle: string): string => `Story: ${clean(leadTitle)}`;

/** The coverage chip's visible text: the number of OTHER sources, `+2`. Empty for a single source. */
export function coverageChipText(sourceCount: number): string {
  return Number.isInteger(sourceCount) && sourceCount > 1 ? `+${sourceCount - 1}` : '';
}

/** The coverage chip's name: "Full coverage: 3 sources". */
export function coverageAriaName(sourceCount: number): string {
  const count = Number.isInteger(sourceCount) && sourceCount > 0 ? sourceCount : 1;
  return `Full coverage: ${count} ${count === 1 ? 'source' : 'sources'}`;
}

/** The full coverage title: "Full coverage · 3 sources". */
export function coverageTitle(sourceCount: number): string {
  return coverageAriaName(sourceCount).replace(': ', ' · ');
}

/** A section heading button's name: "Tech, see all". */
export const sectionHeadingName = (section: string): string => `${clean(section)}, see all`;

/** The stories-per-outlet line of Following: "4 stories today". */
export function storiesTodayText(count: number): string {
  const n = Number.isInteger(count) && count > 0 ? count : 0;
  return `${n} ${n === 1 ? 'story' : 'stories'} today`;
}

// ------------------------------------------------------------------------------------------------ pill

/** The glance of the last fetched feed (`island-glance`'s `news`), or `null` when none is cached. */
export interface NewsGlance {
  headline: string;
  outlet: string;
}

export function parseNewsGlance(value: unknown): NewsGlance | null {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return null;
  const { headline, outlet } = value as Record<string, unknown>;
  if (typeof headline !== 'string' || headline.trim() === '') return null;
  return { headline: headline.trim(), outlet: typeof outlet === 'string' ? outlet.trim() : '' };
}

/** What the pill says for the accessible name: the full headline, or "Top stories". */
export function newsGlanceSay(glance: NewsGlance | null | undefined): string {
  return glance?.headline ? glance.headline : NEWS_GLANCE_FALLBACK;
}

/** The visible pill pieces, shaped like `IslandGlanceText`: the headline (the pill's CSS truncates it), no secondary. */
export function newsGlanceText(glance: NewsGlance | null | undefined): { main: string; secondary: string; prefix: string; short: string } {
  const main = newsGlanceSay(glance);
  return { main, secondary: '', prefix: '', short: '' };
}

/** "News, 3 of 3: {full headline}. Opens the island hub." (an optional alert goes before the hint, as `islandAriaLabel`). */
export function newsPillAriaLabel(glance: NewsGlance | null | undefined, position = 3, total = 3, alertSay = ''): string {
  const warning = alertSay ? ` Alert: ${alertSay}.` : '';
  return `News, ${position} of ${total}: ${newsGlanceSay(glance)}.${warning} Opens the island hub.`;
}
