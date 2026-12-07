// Structured documentation lint (replaces the prose-asserting doc tests, TST-04):
// required files exist, relative markdown links in the active docs resolve, and the docs index's
// backticked document paths exist. It never asserts wording.
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { dirname, join, normalize, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export const ROOT = fileURLToPath(new URL('../', import.meta.url));

export const REQUIRED_FILES = [
  'README.md', 'master_spec.md', 'AGENTS.md', 'CHANGELOG_POLICY.md', 'changelog.md',
  'docs/README.md', 'docs/current-state-brief.md', 'docs/testing/README.md', 'docs/testing/text-test-ledger.md',
];

// Active docs whose links must resolve. Archives, audits and historical plans are excluded on purpose.
const LINKED_DOCS = ['README.md', 'master_spec.md', 'AGENTS.md', 'CHANGELOG_POLICY.md', 'docs/README.md', 'docs/current-state-brief.md'];

function markdownFilesIn(dir) {
  const full = join(ROOT, dir);
  return existsSync(full) ? readdirSync(full).filter((f) => f.endsWith('.md')).map((f) => `${dir}/${f}`) : [];
}

export function stripCode(text) {
  return text.replace(/```[\s\S]*?```/g, '');
}

/** Relative link targets of `[text](target)` links (no http(s)/mailto/anchors-only). */
export function relativeLinks(markdown) {
  const out = [];
  for (const m of stripCode(markdown).matchAll(/\[[^\]]*\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g)) {
    const target = m[1];
    if (/^(?:[a-z][a-z0-9+.-]*:|#|\/\/)/i.test(target)) continue;
    out.push(decodeURI(target.split('#')[0]));
  }
  return out.filter(Boolean);
}

export const SPEC_ENTRY_MAX = 1200;

/**
 * Entries (bullets or paragraphs, one per line) longer than `max` characters. Fenced code blocks and
 * table rows are skipped. Structural cap only: keeps master_spec.md a reference, not a change ledger.
 */
export function oversizedSpecEntries(text, max = SPEC_ENTRY_MAX) {
  const out = [];
  let inFence = false;
  text.split(/\r?\n/).forEach((line, index) => {
    if (/^\s*```/.test(line)) {
      inFence = !inFence;
      return;
    }
    if (inFence || line.trimStart().startsWith('|')) return;
    if (line.length > max) out.push({ line: index + 1, length: line.length });
  });
  return out;
}

export function checkDocs(root = ROOT) {
  const problems = [];
  const spec = join(root, 'master_spec.md');
  if (existsSync(spec)) {
    for (const e of oversizedSpecEntries(readFileSync(spec, 'utf8'))) {
      problems.push(`master_spec.md:${e.line}: entry is ${e.length} chars (cap ${SPEC_ENTRY_MAX}); move detail to module docs or docs/archive/`);
    }
  }
  for (const file of REQUIRED_FILES) {
    if (!existsSync(join(root, file))) problems.push(`required file missing: ${file}`);
  }
  for (const file of [...LINKED_DOCS, ...markdownFilesIn('docs/testing')]) {
    const path = join(root, file);
    if (!existsSync(path)) continue;
    for (const target of relativeLinks(readFileSync(path, 'utf8'))) {
      const resolved = normalize(resolve(dirname(path), target));
      if (!existsSync(resolved)) problems.push(`${file}: broken link ${target}`);
    }
  }
  const index = join(root, 'docs/README.md');
  if (existsSync(index)) {
    for (const m of stripCode(readFileSync(index, 'utf8')).matchAll(/`([^`\s]+\.md)`/g)) {
      const name = m[1];
      const candidates = [name, `docs/${name}`, `docs/archive/${name}`].map((c) => join(root, c));
      if (/^(?:\.\.?\/)?[\w./-]+$/.test(name) && !candidates.some((c) => existsSync(c))) problems.push(`docs/README.md: indexed document not found ${name}`);
    }
  }
  return problems;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const problems = checkDocs();
  for (const p of problems) console.error(`docs:check ${p}`);
  console.log(problems.length ? `docs:check failed (${problems.length})` : 'docs:check ok');
  process.exitCode = problems.length ? 1 : 0;
}
