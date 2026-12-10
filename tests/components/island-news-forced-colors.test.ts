import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

// Island News tab in forced colors and reduced motion (plan 3.12), in the pattern of tests/focusIndicatorForcedColors.test.mjs:
// a structural check over the News components' <style> blocks, next to the island source guard. Rendering is proven in real
// Chromium by tests/browser/specs/island-news.spec.mjs (`forcedColors: 'active'`, `reducedMotion` both ways).
type Rule = { file: string; selector: string; body: string; media: string[] };
type Decl = { name: string; value: string };

/** The style rules of a CSS text as { selector, body, media[] }, descending into @media / @container (as tests/support/cssRules.mjs). */
function extractRules(css: string, file: string): Rule[] {
  const text = css.replace(/\/\*[\s\S]*?\*\//g, '');
  const out: Rule[] = [];
  const parse = (start: number, end: number, media: string[]) => {
    let i = start;
    while (i < end) {
      const open = text.indexOf('{', i);
      if (open < 0 || open >= end) break;
      let depth = 1;
      let j = open + 1;
      while (j < end && depth) { if (text[j] === '{') depth += 1; else if (text[j] === '}') depth -= 1; j += 1; }
      const prelude = text.slice(i, open).trim();
      if (/^@(media|supports|layer|container)/.test(prelude)) parse(open + 1, j - 1, [...media, prelude]);
      else if (!prelude.startsWith('@')) out.push({ file, selector: prelude.replace(/\s+/g, ' '), body: text.slice(open + 1, j - 1), media });
      i = j;
    }
  };
  parse(0, text.length, []);
  return out;
}
const declarations = (body: string): Decl[] => [...body.matchAll(/([\w-]+)\s*:\s*([^;]+?)\s*(?:;|$)/g)].map(([, name, value]) => ({ name: name.toLowerCase(), value }));

const dir = join(__dirname, '..', '..', 'src', 'components', 'island');
const rules = readdirSync(dir)
  .filter((name) => /^(?:News[A-Za-z]*|IslandNewsTab)\.svelte$/.test(name))
  .flatMap((name) => {
    const style = [...readFileSync(join(dir, name), 'utf8').matchAll(/<style[^>]*>([\s\S]*?)<\/style>/g)].map((match) => match[1]).join('\n');
    return extractRules(style, `src/components/island/${name}`);
  });
const forced = rules.filter((rule) => rule.media.some((query) => /forced-colors\s*:\s*active/.test(query)));
const decl = (rule: Rule, name: string) => declarations(rule.body).filter((d) => d.name === name).map((d) => d.value);
const forcedWith = (selector: RegExp, check: (rule: Rule) => boolean) => forced.some((rule) => selector.test(rule.selector) && check(rule));
const highlight = (rule: Rule) => decl(rule, 'background').some((v) => /\bHighlight\b/.test(v)) && decl(rule, 'color').some((v) => /HighlightText/.test(v));

describe('News forced colors and reduced motion', () => {
  it('every News component with styles has a forced-colors block', () => {
    const files = new Set(rules.map((rule) => rule.file));
    for (const name of ['IslandNewsTab', 'NewsStoryRow', 'NewsClusterCard', 'NewsStoryMenu', 'NewsFullCoverage', 'NewsFollowing', 'NewsReader', 'NewsReaderTextMenu', 'NewsArt', 'NewsSource']) {
      const file = `src/components/island/${name}.svelte`;
      expect(files.has(file), `${file} has styles`).toBe(true);
      expect(forced.some((rule) => rule.file === file), `${file} needs an @media (forced-colors: active) block`).toBe(true);
    }
  });

  it('selected pills, checked radios, pressed chips and primary buttons use Highlight / HighlightText with forced-color-adjust: none', () => {
    expect(forcedWith(/aria-selected='true'/, highlight), 'selected pill').toBe(true);
    expect(forcedWith(/aria-checked='true'/, highlight), 'checked radio').toBe(true);
    expect(forcedWith(/aria-pressed='true'/, highlight), 'pressed chip').toBe(true);
    expect(forcedWith(/is-primary/, highlight), 'primary button').toBe(true);
    for (const rule of forced.filter(highlight)) expect(decl(rule, 'forced-color-adjust'), `${rule.file} ${rule.selector}`).toContain('none');
  });

  it('the reading progress uses Highlight, art tiles are Canvas with a GrayText border, and the hero washes are hidden', () => {
    expect(forcedWith(/news-rd-prog/, (rule) => decl(rule, 'background').some((v) => /\bHighlight\b/.test(v)))).toBe(true);
    expect(forcedWith(/^\.news-art$/, (rule) => decl(rule, 'background').includes('Canvas') && decl(rule, 'border').some((v) => /GrayText/.test(v)))).toBe(true);
    for (const wash of [/news-hero-wash/, /news-rd-wash/]) expect(forcedWith(wash, (rule) => decl(rule, 'display').includes('none')), String(wash)).toBe(true);
  });

  it('the story menu, the text options and the toast keep a CanvasText border', () => {
    for (const popover of [/^\.news-menu$/, /^\.news-aa$/, /news-toast/]) {
      expect(forcedWith(popover, (rule) => [...decl(rule, 'border'), ...decl(rule, 'border-color')].some((v) => /CanvasText/.test(v))), String(popover)).toBe(true);
    }
  });

  it('News focus rings are real 2px outlines and none is suppressed with !important', () => {
    const focus = rules.filter((rule) => /:focus-visible/.test(rule.selector) && !rule.media.some((q) => /forced-colors/.test(q)) && decl(rule, 'outline').length > 0);
    expect(focus.length).toBeGreaterThan(5);
    for (const rule of focus) {
      const outlines = decl(rule, 'outline');
      expect(outlines.some((v) => /\b2px solid\b/.test(v)), `${rule.file} ${rule.selector}`).toBe(true);
      expect(outlines.some((v) => /^(?:none|0)\b/.test(v) && /!important/.test(v)), `${rule.file} ${rule.selector}`).toBe(false);
    }
  });

  it('reduced motion turns off the hero parallax, the skeleton pulse and the toast rise', () => {
    const reduced = rules.filter((rule) => rule.media.some((query) => /prefers-reduced-motion:\s*reduce/.test(query)));
    expect(reduced.some((rule) => /news-rd-art/.test(rule.selector) && decl(rule, 'transform').includes('none'))).toBe(true);
    expect(reduced.some((rule) => /news-skel/.test(rule.selector) && decl(rule, 'animation').includes('none'))).toBe(true);
    expect(reduced.some((rule) => /news-toast/.test(rule.selector) && decl(rule, 'animation').includes('none'))).toBe(true);
  });
});
