// Deterministic release metadata: `SHA256SUMS.txt` (verifiable with `sha256sum -c` or Get-FileHash) and the release
// manifest. Output depends only on the inputs: sorted by code point, LF line endings, fixed key order, no timestamp unless
// the caller passes one, and nothing about the build host.
import { createHash } from 'node:crypto';
import { isStrictSemver } from './version.mjs';

const SHA256 = /^[0-9a-f]{64}$/;
const COMMIT = /^[0-9a-f]{40}$/;
const ISO_UTC = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d{1,3})?Z$/;

export const sha256Hex = (data) => createHash('sha256').update(data).digest('hex');

export const expectedInstallerName = (productName, version, arch = 'x64') => `${productName}_${version}_${arch}-setup.exe`;

function assertEntry(entry, label) {
  const { name, sha256 } = entry ?? {};
  if (typeof name !== 'string' || name === '' || name === '.' || name === '..' || /[\u0000-\u001f\u007f/\\*]/.test(name) || name !== name.trim()) {
    throw new Error(`${label}: invalid file name ${JSON.stringify(name)} (a bare file name is required)`);
  }
  if (typeof sha256 !== 'string' || !SHA256.test(sha256)) {
    throw new Error(`${label}: sha256 of ${JSON.stringify(name)} must be 64 lowercase hex digits`);
  }
}

const byName = (a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0);

function assertUniqueNames(entries) {
  const seen = new Set();
  for (const { name } of entries) {
    if (seen.has(name)) throw new Error(`duplicate file name ${JSON.stringify(name)}`);
    seen.add(name);
  }
}

/** `sha256sum` text (hash, two spaces, name, LF) sorted by code point. */
export function buildChecksums(entries) {
  if (!Array.isArray(entries) || entries.length === 0) throw new Error('at least one file is required');
  entries.forEach((entry) => assertEntry(entry, 'checksums'));
  assertUniqueNames(entries);
  return [...entries].sort(byName).map(({ name, sha256 }) => `${sha256}  ${name}\n`).join('');
}

/** Inverse of `buildChecksums`; strict: LF only, trailing newline, exactly two spaces. */
export function parseChecksums(text) {
  if (typeof text !== 'string' || text === '' || !text.endsWith('\n') || text.includes('\r')) {
    throw new Error('checksums must be non-empty LF-terminated text');
  }
  const entries = text.slice(0, -1).split('\n').map((line, index) => {
    const match = /^([0-9a-f]{64}) {2}(.+)$/.exec(line);
    if (!match) throw new Error(`checksums line ${index + 1} is not "<sha256>  <name>"`);
    const entry = { name: match[2], sha256: match[1] };
    assertEntry(entry, `checksums line ${index + 1}`);
    return entry;
  });
  assertUniqueNames(entries);
  return entries;
}

/** The release manifest object with a fixed key order. */
export function buildManifest({ version, commit, signed, updater, files, builtAt }) {
  if (!isStrictSemver(version)) throw new Error(`manifest: invalid version ${JSON.stringify(version)}`);
  if (typeof commit !== 'string' || !COMMIT.test(commit)) throw new Error('manifest: commit must be 40 lowercase hex digits');
  if (typeof signed !== 'boolean') throw new Error('manifest: signed must be a boolean');
  if (updater !== 'disabled' && updater !== 'configured') throw new Error('manifest: updater must be "disabled" or "configured"');
  if (!Array.isArray(files) || files.length === 0) throw new Error('manifest: at least one file is required');
  files.forEach((file) => {
    assertEntry(file, 'manifest');
    if (!Number.isSafeInteger(file.size) || file.size < 0) throw new Error(`manifest: size of ${JSON.stringify(file.name)} must be a non-negative integer`);
  });
  assertUniqueNames(files);
  if (builtAt !== undefined && (typeof builtAt !== 'string' || !ISO_UTC.test(builtAt) || Number.isNaN(Date.parse(builtAt)))) {
    throw new Error('manifest: builtAt must be an ISO 8601 UTC timestamp ending in Z');
  }
  const manifest = { schema: 1, product: 'JasonShell', version, commit, signed, updater };
  if (builtAt !== undefined) manifest.builtAt = builtAt;
  manifest.files = [...files].sort(byName).map(({ name, sha256, size }) => ({ name, sha256, size }));
  return manifest;
}

export const renderManifest = (manifest) => `${JSON.stringify(manifest, null, 2)}\n`;
