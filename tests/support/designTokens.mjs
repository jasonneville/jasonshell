import postcss from 'postcss';
import { readRepoFile } from './repoSource.mjs';

const scale = /^--js-(?:text|leading|weight|radius|space|control|target|duration|ease|elevation|font-mono|type|z)(?:-|$)/;
const tokens = new Map();
// Only the default :root values: density and reduced-motion blocks come later.
for (const node of postcss.parse(readRepoFile('src/ui/tokens.css')).nodes) {
  if (node.type !== 'rule' || !node.selectors.includes(':root')) continue;
  node.each((decl) => { if (decl.type === 'decl' && scale.test(decl.prop) && !tokens.has(decl.prop)) tokens.set(decl.prop, decl.value); });
}

/** Replaces design-scale tokens with their default values, so geometry contracts assert what is painted. */
export function resolveDesignTokens(text) {
  let previous;
  do {
    previous = text;
    text = text.replace(/var\((--js-[\w-]+)\)/g, (whole, name) => tokens.get(name) ?? whole);
  } while (text !== previous);
  return text;
}

/** Last declarations of an exact selector in a stylesheet or a component's <style>. */
export function ruleDeclarations(path, selector) {
  const source = readRepoFile(path);
  const css = path.endsWith('.svelte') ? [...source.matchAll(/<style[^>]*>([\s\S]*?)<\/style>/g)].map((match) => match[1]).join('\n') : source;
  const found = {};
  let seen = false;
  postcss.parse(css).walkRules((rule) => {
    if (!rule.selectors.includes(selector) || rule.parent.type === 'atrule') return;
    seen = true;
    rule.walkDecls((decl) => { found[decl.prop] = resolveDesignTokens(decl.value.replace(/\s+/g, ' ')); });
  });
  if (!seen) throw new Error(`${path}: no rule for ${selector}`);
  return found;
}
