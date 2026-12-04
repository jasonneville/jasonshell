import type { QuickCommandRunHistoryEntry } from '../../lib/quickCommands';

export type TranscriptTokenKind = 'prompt' | 'path' | 'url' | 'level-error' | 'level-warning' | 'level-success' | 'level-info';
export type TranscriptSegment = { text: string; kind: TranscriptTokenKind | null };

export const TRANSCRIPT_FONT_DEFAULT_PX = 11;
export const TRANSCRIPT_FONT_MIN_PX = 9;
export const TRANSCRIPT_FONT_MAX_PX = 28;
export const TRANSCRIPT_SEGMENT_CACHE_LIMIT = 256;
/** DOM rows rendered per run before "Show earlier"; Rust/lib already cap a run at 256 rows. */
export const TRANSCRIPT_INITIAL_ROWS = 64;
export const TRANSCRIPT_ROWS_STEP = 64;

type TranscriptLine = QuickCommandRunHistoryEntry['transcript'][number];

/** The newest `visible` rows, plus a leading `system` marker (e.g. truncation notice) kept above the hidden rows. */
export function transcriptWindow(lines: readonly TranscriptLine[], visible: number): { rows: TranscriptLine[]; pinned: TranscriptLine | null; hidden: number } {
  const start = Math.max(0, lines.length - Math.max(1, visible));
  if (start === 0) return { rows: lines.slice(), pinned: null, hidden: 0 };
  const pinned = lines[0].kind === 'system' ? lines[0] : null;
  return { rows: lines.slice(start), pinned, hidden: start - (pinned ? 1 : 0) };
}

const TRANSCRIPT_PROMPT_PATTERN = /^((?:PS\s+)?(?:(?:[A-Za-z]:[\\/]|~[\\/]|\.\.[\\/]|\.\/[\\/]|[^\s:@]+@[^\s:@]+[:/]|[^\s]+:[\\/])[^^\n]*?[>$#❯])\s+)/u;
const TRANSCRIPT_TOKEN_PATTERNS = [
  { kind: 'url' as const, pattern: /\bhttps?:\/\/[^\s<>"'`]+/iu },
  { kind: 'path' as const, pattern: /\b(?:[A-Za-z]:[\\/](?:[^\\/\s<>:"|?*]+[\\/])*[^\\/\s<>:"|?*]+|\\\\[^\s<>:"|?*]+(?:\\[^\s<>:"|?*]+)+|~[\\/][^\s<>"'`]+|\.\.[\\/][^\s<>"'`]+|\.\/[^^\s<>"'`]+)/u },
  { kind: 'level-error' as const, pattern: /\b(?:error|fatal|failed|failure|panic|crash|exception|err)\b/iu },
  { kind: 'level-warning' as const, pattern: /\b(?:warn|warning|caution|deprecated|todo)\b/iu },
  { kind: 'level-success' as const, pattern: /\b(?:success|succeeded|ok|done|complete|completed|passed|pass|ready)\b/iu },
  { kind: 'level-info' as const, pattern: /\b(?:info|debug|trace)\b/iu }
];

/** Split one transcript line into a leading shell prompt and highlighted url/path/level tokens. */
export function tokenizeTranscriptBody(body: string): TranscriptSegment[] {
  if (!body) return [];
  const promptMatch = body.match(TRANSCRIPT_PROMPT_PATTERN);
  const segments: TranscriptSegment[] = [];
  let remainder = body;
  if (promptMatch?.[1]) {
    segments.push({ text: promptMatch[1], kind: 'prompt' });
    remainder = body.slice(promptMatch[1].length);
  }
  let index = 0;
  while (index < remainder.length) {
    let nextMatch: { kind: TranscriptTokenKind; start: number; end: number; text: string } | null = null;
    for (const candidate of TRANSCRIPT_TOKEN_PATTERNS) {
      const match = remainder.slice(index).match(candidate.pattern);
      if (!match || match.index === undefined) continue;
      const start = index + match.index;
      const text = match[0];
      const end = start + text.length;
      if (!nextMatch || start < nextMatch.start || (start === nextMatch.start && end > nextMatch.end)) {
        nextMatch = { kind: candidate.kind, start, end, text };
      }
    }
    if (!nextMatch) {
      segments.push({ text: remainder.slice(index), kind: null });
      break;
    }
    if (nextMatch.start > index) {
      segments.push({ text: remainder.slice(index, nextMatch.start), kind: null });
    }
    segments.push({ text: nextMatch.text, kind: nextMatch.kind });
    index = nextMatch.end;
  }
  return segments;
}

/** Bounded insertion-order cache of tokenized lines; a settled line never changes, so it is keyed by run and sequence. */
export class TranscriptSegmentCache {
  readonly #entries = new Map<string, TranscriptSegment[]>();
  readonly #limit: number;

  constructor(limit = TRANSCRIPT_SEGMENT_CACHE_LIMIT) {
    this.#limit = limit;
  }

  get size() {
    return this.#entries.size;
  }

  segments(runId: string, sequence: number | null | undefined, fallbackKey: string, body: string): TranscriptSegment[] {
    if (!body) return [];
    const cacheKey = sequence === undefined || sequence === null ? `${runId}:fallback:${fallbackKey}` : `${runId}:${sequence}`;
    const cached = this.#entries.get(cacheKey);
    if (cached) return cached;
    const segments = tokenizeTranscriptBody(body);
    this.#entries.set(cacheKey, segments);
    while (this.#entries.size > this.#limit) {
      const oldest = this.#entries.keys().next().value;
      if (oldest === undefined) break;
      this.#entries.delete(oldest);
    }
    return segments;
  }
}

export function transcriptLineClass(kind: string): string {
  if (kind === 'stderr') return 'command-transcript-line--stderr';
  if (kind === 'system') return 'command-transcript-line--system';
  if (kind === 'input-request') return 'command-transcript-line--prompt';
  if (kind === 'input-submitted') return 'command-transcript-line--command';
  if (kind === 'confirm') return 'command-transcript-line--success';
  if (kind === 'inputs') return 'command-transcript-line--inputs';
  return '';
}

export function clampTranscriptFontSize(value: number): number {
  return Math.min(TRANSCRIPT_FONT_MAX_PX, Math.max(TRANSCRIPT_FONT_MIN_PX, Math.round(value)));
}

export function isTranscriptFontZoomKey(event: Pick<KeyboardEvent, 'ctrlKey' | 'altKey' | 'metaKey' | 'shiftKey' | 'key'>): boolean {
  if (!event.ctrlKey || event.altKey || event.metaKey) return false;
  if (event.key === '-' && !event.shiftKey) return true;
  return event.key === '+' || event.key === '=';
}

export function historyRunKey(run: QuickCommandRunHistoryEntry): string {
  return run.runId || `${run.commandId}:${run.processId}:${run.startedAtEpochMs}`;
}

export function historyRunStatus(run: QuickCommandRunHistoryEntry): string {
  if (run.running) return 'Running';
  if (run.exitCode === 0) return 'Completed';
  if (run.exitCode === null) return 'Ended';
  return `Exit ${run.exitCode}`;
}

/** The run Output shows for a command: a live run first, otherwise the most recently started one. */
export function latestRunFor(runs: readonly QuickCommandRunHistoryEntry[], commandId: string): QuickCommandRunHistoryEntry | null {
  let latest: QuickCommandRunHistoryEntry | null = null;
  for (const run of runs) {
    if (run.commandId !== commandId) continue;
    if (!latest || (run.running && !latest.running) || (run.running === latest.running && run.startedAtEpochMs > latest.startedAtEpochMs)) latest = run;
  }
  return latest;
}

/** The newest stop/exit control line of a run, or null while none has been seen. */
export function latestRunControlKind(run: QuickCommandRunHistoryEntry): string | null {
  return [...run.transcript].reverse().find((line) =>
    line.kind === 'stopping' || line.kind === 'stop-failed' || line.kind === 'stopped' || line.kind === 'exit'
  )?.kind ?? null;
}

export function normalizeDraftLength(value: string, maxLength: number): string {
  return Array.from(value).slice(0, maxLength).join('');
}
