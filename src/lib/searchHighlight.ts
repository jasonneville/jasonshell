export type HighlightRun = { text: string; highlighted: boolean };

/**
 * Contiguous highlighted/plain runs of `text`. `spans` is the engine's flat `[start, length, ...]` array of
 * code-point offsets; spans may be unsorted, adjacent or overlapping, and invalid ones are clamped or ignored.
 * The runs always concatenate back to `text`.
 */
export function highlightRuns(text: string, spans?: readonly number[]): HighlightRun[] {
  if (!text) return [];
  if (!spans || spans.length < 2) return [{ text, highlighted: false }];

  const characters = Array.from(text);
  const marked = new Array<boolean>(characters.length).fill(false);
  let any = false;
  for (let index = 0; index + 1 < spans.length; index += 2) {
    const start = spans[index];
    const length = spans[index + 1];
    if (!Number.isFinite(start) || !Number.isFinite(length) || length <= 0) continue;
    const from = Math.max(0, Math.floor(start));
    const to = Math.min(characters.length, Math.floor(start) + Math.floor(length));
    for (let offset = from; offset < to; offset += 1) {
      marked[offset] = true;
      any = true;
    }
  }
  if (!any) return [{ text, highlighted: false }];

  const runs: HighlightRun[] = [];
  let runStart = 0;
  for (let index = 1; index <= characters.length; index += 1) {
    if (index === characters.length || marked[index] !== marked[runStart]) {
      runs.push({ text: characters.slice(runStart, index).join(''), highlighted: marked[runStart] });
      runStart = index;
    }
  }
  return runs;
}
