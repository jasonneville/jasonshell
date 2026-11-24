// Node test preload (`node --import`): the large surfaces were decomposed into feature modules.
// A source-reading test that still names a surface file gets the surface followed by the modules it
// was split into (tests/fixtures/surfaceModules.json). Without this, every negative guard over a
// surface would pass vacuously because the composition file no longer contains the code.
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { syncBuiltinESMExports } from 'node:module';

const root = fileURLToPath(new URL('../../', import.meta.url));
const readFileSync = fs.readFileSync;
const readFile = fsp.readFile;
const modules = JSON.parse(readFileSync(path.join(root, 'tests/fixtures/surfaceModules.json'), 'utf8'));
const byPath = new Map(Object.entries(modules).map(([surface, parts]) => [path.join(root, surface).toLowerCase(), parts]));

// Structured checks parse the real component; they must never see the concatenation.
const STRUCTURED_READERS = /designSystemGuard|svelteRunesGuard|svelteControls|designTokens|textAssertion|ipcContracts/;

function partsFor(target) {
  try {
    const file = target instanceof URL ? fileURLToPath(target) : String(target);
    const parts = byPath.get(path.resolve(file).toLowerCase()) ?? null;
    return parts && STRUCTURED_READERS.test(new Error().stack ?? '') ? null : parts;
  } catch {
    return null;
  }
}

function expand(text, parts) {
  return [text, ...parts.map((part) => `\n/* surface module: ${part} */\n${readFileSync(path.join(root, part), 'utf8')}`)].join('');
}

fs.readFileSync = function patched(target, options) {
  const result = readFileSync.call(this, target, options);
  const parts = typeof result === 'string' ? partsFor(target) : null;
  return parts ? expand(result, parts) : result;
};

fsp.readFile = async function patched(target, options) {
  const result = await readFile.call(this, target, options);
  const parts = typeof result === 'string' ? partsFor(target) : null;
  return parts ? expand(result, parts) : result;
};

syncBuiltinESMExports();
