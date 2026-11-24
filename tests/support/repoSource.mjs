import { readFileSync } from 'node:fs';

/** Reads a repo-relative text file; a missing/unreadable file throws instead of yielding ''. */
export function readRepoFile(relativeFromRepoRoot) {
  const url = new URL(`../../${relativeFromRepoRoot}`, import.meta.url);
  try {
    return readFileSync(url, 'utf8');
  } catch (error) {
    throw new Error(`Required source file is missing or unreadable: ${relativeFromRepoRoot} (${error.code ?? error.message})`, { cause: error });
  }
}

/**
 * Whitespace/format-insensitive view of Rust source for text-contract tests, so rustfmt line wrapping
 * and trailing commas do not change what a pattern matches. Collapses whitespace, drops padding inside
 * parentheses/brackets, drops trailing commas before a closing delimiter, and joins `.method` chains.
 */
export function normalizeRust(source) {
  return source
    .replace(/\s+/g, ' ')
    .replace(/,\s?([)\]])/g, '$1')
    .replace(/,(\s?\})/g, '$1')
    .replace(/([(\[])\s/g, '$1')
    .replace(/\s([)\]])/g, '$1')
    .replace(/\s\.(?=[A-Za-z_])/g, '.')
    .trim();
}

/** Like readRepoFile but with LF line endings (autocrlf-safe for brace/regex block parsers). */
export function readRepoFileLf(relativeFromRepoRoot) {
  return readRepoFile(relativeFromRepoRoot).replace(/\r\n/g, '\n');
}
