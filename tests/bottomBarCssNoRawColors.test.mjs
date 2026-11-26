import assert from 'node:assert/strict';
import test from 'node:test';
import postcss from 'postcss';
import { readRepoFile } from './support/repoSource.mjs';

// VIS-22 ratchet: the bottom bar stylesheet owns no raw colour literals. Every colour comes from a theme/semantic token
// (var(--js-*)), so light themes, custom themes and forced-colors stay coherent. The baseline is zero: never raise it.
const PATH = 'src/components/BottomBar.css';
const root = postcss.parse(readRepoFile(PATH), { from: PATH });

const RAW_COLOR = /#[0-9a-fA-F]{3,8}\b|\b(?:rgb|rgba|hsl|hsla|hwb|lab|lch|oklab|oklch|color)\(/i;
const NAMED = /(?<![\w-])(?:white|black|red|green|blue|yellow|orange|gold|amber|cyan|magenta|silver|gray|grey|navy|teal|purple|pink|lime|aqua)(?![\w-])/i;
const COLOR_PROPS = /^(?:color|background(?:-color|-image)?|border(?:-(?:top|right|bottom|left))?(?:-color)?|outline(?:-color)?|box-shadow|text-shadow|fill|stroke|caret-color|accent-color|text-decoration-color)$/;

const found = [];
root.walkDecls((decl) => {
  const withoutVars = decl.value.replace(/var\((?:[^()]|\([^()]*\))*\)/g, 'var()');
  const hit = withoutVars.match(RAW_COLOR)?.[0]
    ?? (COLOR_PROPS.test(decl.prop) ? withoutVars.match(NAMED)?.[0] : undefined);
  if (hit) found.push(`${PATH}:${decl.source?.start?.line} ${decl.prop}: ${decl.value}  (raw colour ${hit})`);
});

test('BottomBar.css contains no raw hex / rgb(a) / hsl(a) / named colour literals', () => {
  assert.deepEqual(found, [], `Replace raw colours with theme tokens:\n${found.join('\n')}`);
});

test('the ratchet scanner flags the known offenders (guards against a scanner that matches nothing)', () => {
  const probe = postcss.parse('.a{box-shadow: inset 0 4px 0 #ffd54f} .b{background: rgba(147, 202, 249, .96)} .c{color: var(--js-color-text, #fff)} .d{border-color: white}');
  const hits = [];
  probe.walkDecls((decl) => {
    const withoutVars = decl.value.replace(/var\((?:[^()]|\([^()]*\))*\)/g, 'var()');
    if (withoutVars.match(RAW_COLOR) || (COLOR_PROPS.test(decl.prop) && withoutVars.match(NAMED))) hits.push(decl.prop);
  });
  assert.deepEqual(hits, ['box-shadow', 'background', 'border-color']);
});
