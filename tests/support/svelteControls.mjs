import { parse } from 'svelte/compiler';
import { readRepoFile } from './repoSource.mjs';

/** Every element and component in a component's markup, with attribute source text. */
export function markupNodes(path) {
  const source = readRepoFile(path).replace(/\r\n/g, '\n');
  const nodes = [];
  const visit = (value) => {
    if (!value || typeof value !== 'object') return;
    if (Array.isArray(value)) { value.forEach(visit); return; }
    if (value.type === 'RegularElement' || value.type === 'Component') {
      const attrs = {};
      for (const attribute of value.attributes) {
        const text = source.slice(attribute.start, attribute.end);
        const name = attribute.type === 'OnDirective' ? `on:${attribute.name}` : attribute.type === 'BindDirective' ? `bind:${attribute.name}` : attribute.name;
        if (name) attrs[name] = attribute.value === true ? 'true' : text.includes('=') ? text.slice(text.indexOf('=') + 1).replace(/^["{]|["}]$/g, '') : text.replace(/[{}]/g, '');
      }
      nodes.push({ name: value.name, attrs, source: source.slice(value.start, value.end) });
    }
    for (const key of Object.keys(value)) if (key !== 'metadata' && key !== 'parent') visit(value[key]);
  };
  visit(parse(source, { modern: true }).fragment);
  return nodes;
}

/** The single control with this accessible name, whatever component renders it. */
export function control(path, label) {
  const matches = markupNodes(path).filter(({ attrs }) => [attrs.label, attrs['aria-label'], attrs.ariaLabel].includes(label));
  if (matches.length !== 1) throw new Error(`${path}: expected one control labelled ${label}, found ${matches.length}`);
  return matches[0];
}

/**
 * Inline style declarations in markup: style="..." text, style={`...`} and style:prop.
 * Expressions become var(--expression), so only literal values keep their numbers.
 */
export function inlineStyles(path) {
  const source = readRepoFile(path).replace(/\r\n/g, '\n');
  const literalText = (part) => {
    if (part.type === 'Text') return part.data;
    if (part.type === 'ExpressionTag') return literalText(part.expression);
    if (part.type === 'TemplateLiteral') return part.quasis.map((quasi) => quasi.value.cooked).join('var(--expression)');
    if (part.type === 'Literal') return String(part.value);
    if (part.type === 'ConditionalExpression') return `${literalText(part.consequent)};${literalText(part.alternate)}`;
    return 'var(--expression)';
  };
  const styles = [];
  const visit = (value) => {
    if (!value || typeof value !== 'object') return;
    if (Array.isArray(value)) { value.forEach(visit); return; }
    if ((value.type === 'Attribute' && value.name === 'style') || value.type === 'StyleDirective') {
      const parts = Array.isArray(value.value) ? value.value : [value.value];
      const text = parts.map((part) => (part && part !== true ? literalText(part) : '')).join('');
      // A declaration that starts with an expression is a spliced style string, not a property.
      const statements = text.replace(/(^|;)\s*(?:var\(--expression\)\s*)+/g, '$1');
      styles.push(value.type === 'StyleDirective' ? `${value.name}: ${text.split(';').join(`; ${value.name}: `)}` : statements);
    }
    for (const key of Object.keys(value)) if (key !== 'metadata' && key !== 'parent') visit(value[key]);
  };
  visit(parse(source, { modern: true }).fragment);
  return styles;
}
