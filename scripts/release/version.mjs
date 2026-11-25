// One release version, four files. `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json` and the
// `jason-shell` entry of `src-tauri/Cargo.lock` (checked by `cargo build --locked`) must agree, and a release tag must be
// `v<version>`. Usable as a library (tests, the release script) and as a CLI (`npm run release:verify-versions`).
import { readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
const PACKAGE_NAME = 'jason-shell';

export const VERSION_FILES = Object.freeze([
  'package.json',
  'src-tauri/Cargo.toml',
  'src-tauri/tauri.conf.json',
  'src-tauri/Cargo.lock',
]);

// MAJOR.MINOR.PATCH[-prerelease], no leading zeros, no build metadata (it is ignored by semver comparison and by the
// updater, so two builds differing only in metadata would be indistinguishable).
const SEMVER = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-(0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*)(\.(0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*))*)?$/;

export const isStrictSemver = (value) => typeof value === 'string' && SEMVER.test(value);

export const expectedTag = (version) => `v${version}`;

/** `[package].version` of a Cargo manifest, or null when absent or inherited (`version.workspace = true`). */
export function parseCargoPackageVersion(toml) {
  let inPackage = false;
  for (const raw of String(toml).split(/\r?\n/)) {
    const line = raw.trim();
    const header = /^\[([^\]]+)\]$/.exec(line);
    if (header) {
      inPackage = header[1].trim() === 'package';
      continue;
    }
    if (!inPackage) continue;
    const match = /^version\s*=\s*"([^"]*)"\s*(#.*)?$/.exec(line);
    if (match) return match[1];
  }
  return null;
}

/** Version of the Cargo.lock package named exactly `name`, or null. */
export function parseCargoLockVersion(lock, name) {
  for (const block of String(lock).split(/^\[\[package\]\]\s*$/m).slice(1)) {
    const packageName = /^name\s*=\s*"([^"]*)"\s*$/m.exec(block);
    if (!packageName || packageName[1] !== name) continue;
    const version = /^version\s*=\s*"([^"]*)"\s*$/m.exec(block);
    return version ? version[1] : null;
  }
  return null;
}

function jsonVersion(text) {
  try {
    const value = JSON.parse(text)?.version;
    return typeof value === 'string' ? value : null;
  } catch {
    return null;
  }
}

/** Reads the four version sources. A missing or unreadable file yields null (reported by `checkVersions`). */
export function readVersions(root = REPO_ROOT, readFile = readFileSync) {
  const read = (relative) => {
    try {
      return String(readFile(join(root, relative)));
    } catch {
      return null;
    }
  };
  const text = Object.fromEntries(VERSION_FILES.map((file) => [file, read(file)]));
  const orNull = (value, parse) => (value === null ? null : parse(value));
  return {
    'package.json': orNull(text['package.json'], jsonVersion),
    'src-tauri/Cargo.toml': orNull(text['src-tauri/Cargo.toml'], parseCargoPackageVersion),
    'src-tauri/tauri.conf.json': orNull(text['src-tauri/tauri.conf.json'], jsonVersion),
    'src-tauri/Cargo.lock': orNull(text['src-tauri/Cargo.lock'], (lock) => parseCargoLockVersion(lock, PACKAGE_NAME)),
  };
}

/** `{ ok, version, problems }`; `version` is only set when every source agrees. `tag` is checked against `v<version>`. */
export function checkVersions(versions, { tag } = {}) {
  const problems = [];
  const reference = versions['package.json'];
  for (const file of VERSION_FILES) {
    const value = versions[file];
    if (value === null || value === undefined) {
      problems.push(`${file}: no version found`);
    } else if (!isStrictSemver(value)) {
      problems.push(`${file}: "${value}" is not a MAJOR.MINOR.PATCH[-prerelease] version (build metadata and leading zeros are not allowed)`);
    } else if (file !== 'package.json' && isStrictSemver(reference) && value !== reference) {
      problems.push(`${file}: version ${value} differs from package.json (${reference})`);
    }
  }
  const agreed = problems.length === 0 ? reference : null;
  if (tag !== undefined) {
    if (agreed === null) {
      problems.push(`tag "${tag}" cannot be verified because the versions are not in sync`);
    } else if (tag !== expectedTag(agreed)) {
      problems.push(`tag "${tag}" does not match the version ${agreed} (expected ${expectedTag(agreed)})`);
    }
  }
  const ok = problems.length === 0;
  return { ok, version: ok ? reference : null, problems };
}

function parseCliArgs(argv) {
  const options = { root: REPO_ROOT, tag: undefined };
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    if (flag !== '--root' && flag !== '--tag') throw new Error(`unknown argument: ${flag}`);
    const value = argv[index + 1];
    if (value === undefined || value.startsWith('--')) throw new Error(`${flag} needs a value`);
    options[flag === '--root' ? 'root' : 'tag'] = value;
    index += 1;
  }
  return options;
}

function main(argv) {
  let options;
  try {
    options = parseCliArgs(argv);
  } catch (error) {
    console.error(`${error.message}\nusage: node scripts/release/version.mjs [--root <dir>] [--tag vX.Y.Z]`);
    return 2;
  }
  const result = checkVersions(readVersions(resolve(options.root)), { tag: options.tag });
  if (!result.ok) {
    for (const problem of result.problems) console.error(`version check failed: ${problem}`);
    return 1;
  }
  console.log(`versions in sync: ${result.version}${options.tag === undefined ? '' : ` (tag ${options.tag})`}`);
  return 0;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exitCode = main(process.argv.slice(2));
}
