import { Text } from '@codemirror/state';

export interface StackTextEditorChange {
  /** Draft differs from the persisted baseline (same result as comparing the full strings). */
  dirty: boolean;
  /** CodeMirror document length (characters, line breaks counted as one). */
  length: number;
  lines: number;
  /** Materializes the document string on demand; memoized per document snapshot. */
  text(): string;
}

const LINE_BREAK = /\r\n?|\n/;

/**
 * Tracks draft-vs-baseline dirtiness without serializing the document. Length is checked first and `Text.eq`
 * exits at the first differing line, so a keystroke never costs O(document). A baseline containing `\r` can never
 * equal the `\n`-normalized editor text, which matches the legacy string comparison: every edit leaves it dirty.
 */
export function createDraftTracker(readBaseline: () => string) {
  let baselineSource: string | null = null;
  let baseline = Text.empty;
  let baselineHasCarriageReturn = false;
  let memoDoc: Text | null = null;
  let memoText = '';

  function baselineText() {
    const source = readBaseline();
    if (source !== baselineSource) {
      baselineSource = source;
      baseline = Text.of(source.split(LINE_BREAK));
      baselineHasCarriageReturn = source.includes('\r');
    }
    return baseline;
  }

  return {
    describe(doc: Text): StackTextEditorChange {
      const base = baselineText();
      const dirty = baselineHasCarriageReturn || doc.length !== base.length || !doc.eq(base);
      return {
        dirty,
        length: doc.length,
        lines: doc.lines,
        text() {
          if (memoDoc !== doc) {
            memoText = doc.toString();
            memoDoc = doc;
          }
          return memoText;
        }
      };
    }
  };
}
