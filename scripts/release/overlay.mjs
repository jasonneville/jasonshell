// Build-time Tauri config overlay: the only way updater and signing configuration enter a build.
//
// The committed `tauri.conf.json` carries no key, endpoint, certificate or updater artifact setting. A release build
// generates `tauri.release.overlay.json` from environment variables and hands it to `tauri build --config`. Unset means
// unsigned and updater disabled (the app then reports that truthfully). Secret values (`TAURI_SIGNING_PRIVATE_KEY` and its
// password) are never read into any structure: only the presence of the key is tested, and the Tauri CLI reads the value
// itself from the process environment. Error messages name the variable, never a value.
import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export const ENV = Object.freeze({
  UPDATER_PUBKEY: 'JASONSHELL_UPDATER_PUBKEY',
  UPDATER_ENDPOINTS: 'JASONSHELL_UPDATER_ENDPOINTS',
  SIGN_THUMBPRINT: 'JASONSHELL_SIGN_CERT_THUMBPRINT',
  SIGN_TIMESTAMP_URL: 'JASONSHELL_SIGN_TIMESTAMP_URL',
  SIGNING_PRIVATE_KEY: 'TAURI_SIGNING_PRIVATE_KEY',
});

export const MAX_ENDPOINTS = 3;
const MAX_ENDPOINT_LENGTH = 2048;
const MAX_PUBKEY_LENGTH = 1024;
const MINISIGN_KEY_LINE_LENGTH = 56; // base64 of: 2 byte algorithm + 8 byte key id + 32 byte Ed25519 key

export class OverlayError extends Error {
  constructor(code, field, detail) {
    super(`${field}: ${detail}`);
    this.name = 'OverlayError';
    this.code = code;
    this.field = field;
  }
}

/** Trimmed value of an environment variable, or undefined when unset or blank. */
function read(env, name) {
  const value = env[name];
  if (typeof value !== 'string') return undefined;
  const trimmed = value.trim();
  return trimmed === '' ? undefined : trimmed;
}

/**
 * Classifies one updater endpoint. Same rules as the Rust `UpdaterConfig::from_plugin_config`: https only, no
 * credentials, no fragment, no control characters or spaces, a host, bounded length. `{{target}}`-style placeholders pass.
 */
export function validateEndpoint(url) {
  if (typeof url !== 'string' || url.length === 0 || url.length > MAX_ENDPOINT_LENGTH || /[\u0000- \u007f]/.test(url)) {
    return { ok: false, code: 'invalid-endpoint' };
  }
  const colon = url.indexOf(':');
  if (colon <= 0) return { ok: false, code: 'invalid-endpoint' };
  const scheme = url.slice(0, colon);
  if (scheme.toLowerCase() !== 'https') {
    return { ok: false, code: /^[A-Za-z]+$/.test(scheme) ? 'insecure-endpoint' : 'invalid-endpoint' };
  }
  const rest = url.slice(colon + 1);
  if (!rest.startsWith('//')) return { ok: false, code: 'invalid-endpoint' };
  const authority = rest.slice(2).split(/[/?]/, 1)[0];
  if (authority === '' || authority.includes('@') || authority.startsWith(':') || rest.includes('#')) {
    return { ok: false, code: 'invalid-endpoint' };
  }
  return { ok: true };
}

function parseEndpoints(raw) {
  const endpoints = raw.split(',').map((entry) => entry.trim());
  if (endpoints.length > MAX_ENDPOINTS) {
    throw new OverlayError('too-many-endpoints', ENV.UPDATER_ENDPOINTS, `at most ${MAX_ENDPOINTS} endpoints are allowed`);
  }
  endpoints.forEach((endpoint, index) => {
    const result = validateEndpoint(endpoint);
    if (result.ok) return;
    const reason = result.code === 'insecure-endpoint' ? 'must use https' : 'is not a valid https URL (no credentials, fragment, spaces or control characters)';
    throw new OverlayError(result.code, ENV.UPDATER_ENDPOINTS, `endpoint ${index + 1} ${reason}`);
  });
  return endpoints;
}

function validatePubkey(value) {
  const fail = (detail) => new OverlayError('invalid-pubkey', ENV.UPDATER_PUBKEY, detail);
  if (value.length > MAX_PUBKEY_LENGTH) throw fail(`is longer than ${MAX_PUBKEY_LENGTH} characters`);
  if (!/^[A-Za-z0-9+/]+={0,2}$/.test(value)) throw fail('must be the base64 text of a minisign public key file');
  const lines = Buffer.from(value, 'base64').toString('utf8').split('\n').map((line) => line.trimEnd());
  const comment = lines[0] ?? '';
  const key = lines[1] ?? '';
  if (!comment.startsWith('untrusted comment:') || /secret/i.test(comment)) {
    throw fail('is not a minisign PUBLIC key (a secret key must never be configured here)');
  }
  const decoded = /^[A-Za-z0-9+/]+={0,2}$/.test(key) ? Buffer.from(key, 'base64') : Buffer.alloc(0);
  if (key.length !== MINISIGN_KEY_LINE_LENGTH || decoded.length !== 42 || decoded[0] !== 0x45 || decoded[1] !== 0x64) {
    throw fail('does not contain a minisign Ed25519 public key line');
  }
  return value;
}

function validateThumbprint(value) {
  const compact = value.replace(/\s+/g, '');
  if (!/^[0-9A-Fa-f]{40}$/.test(compact)) {
    throw new OverlayError('invalid-thumbprint', ENV.SIGN_THUMBPRINT, 'must be a 40 hex digit SHA-1 certificate thumbprint');
  }
  return compact.toUpperCase();
}

function validateTimestampUrl(value) {
  const fail = () => new OverlayError('invalid-timestamp-url', ENV.SIGN_TIMESTAMP_URL, 'must be an https URL without credentials');
  if (/[\u0000- \u007f]/.test(value)) throw fail();
  let parsed;
  try {
    parsed = new URL(value);
  } catch {
    throw fail();
  }
  if (parsed.protocol !== 'https:' || parsed.hostname === '' || parsed.username !== '' || parsed.password !== '' || parsed.hash !== '') throw fail();
  return value;
}

// Read straight from the environment (not part of the frozen ENV table): it is set by GitHub Actions, never by a person.
const REPOSITORY_ENV = 'GITHUB_REPOSITORY';
const BASE_URL_ENV_NAME = 'JASONSHELL_UPDATE_BASE_URL';
const REPOSITORY_PATTERN = /^[A-Za-z0-9-]+\/[A-Za-z0-9._-]+$/;

/** A trimmed `owner/name` GITHUB_REPOSITORY, or undefined when unset or not strictly valid. Never echoed anywhere. */
function validRepository(raw) {
  if (raw === undefined || !REPOSITORY_PATTERN.test(raw)) return undefined;
  const name = raw.slice(raw.indexOf('/') + 1);
  return name === '.' || name === '..' ? undefined : raw;
}

/**
 * Resolves the updater feed without any network or file access. Explicit configuration always wins; otherwise a valid
 * GITHUB_REPOSITORY derives the GitHub Releases feed. The updater needs a public key to be enabled at all.
 * `reason` names the missing or invalid variable, never its value.
 */
export function resolveUpdaterConfig(env, { version } = {}) {
  const pubkey = read(env, ENV.UPDATER_PUBKEY);
  const explicitEndpoints = read(env, ENV.UPDATER_ENDPOINTS);
  // Only spaces and tabs are stripped: a value with an embedded or trailing newline is malformed, not a repository.
  const repositoryRaw = read(env, REPOSITORY_ENV) === undefined ? undefined : env[REPOSITORY_ENV].replace(/^[ \t]+|[ \t]+$/g, '');
  const repository = validRepository(repositoryRaw);
  const explicitBase = read(env, BASE_URL_ENV_NAME);

  let baseUrl;
  let baseUrlSource = 'none';
  if (explicitBase !== undefined) {
    baseUrl = explicitBase.replace(/\/+$/, '');
    baseUrlSource = 'explicit';
  } else if (repository !== undefined && typeof version === 'string' && version !== '') {
    baseUrl = `https://github.com/${repository}/releases/download/v${version}`;
    baseUrlSource = 'derived';
  }

  const disabled = (reason) => ({ enabled: false, endpoints: [], endpointsSource: 'none', baseUrl, baseUrlSource, reason });
  if (pubkey === undefined) return disabled(`${ENV.UPDATER_PUBKEY} is not set`);
  if (explicitEndpoints !== undefined) {
    return { enabled: true, endpoints: explicitEndpoints.split(',').map((entry) => entry.trim()), endpointsSource: 'explicit', baseUrl, baseUrlSource, reason: '' };
  }
  if (repository === undefined) {
    const why = repositoryRaw === undefined ? `${REPOSITORY_ENV} is not set` : `${REPOSITORY_ENV} is not a valid owner/name`;
    return disabled(`${ENV.UPDATER_ENDPOINTS} is not set and ${why}, so no update endpoint can be derived`);
  }
  return {
    enabled: true,
    endpoints: [`https://github.com/${repository}/releases/latest/download/latest.json`],
    endpointsSource: 'derived',
    baseUrl,
    baseUrlSource,
    reason: '',
  };
}

/** `{ overlay, summary }` for a process environment. Throws `OverlayError` for any invalid or half-configured input. */
export function buildOverlay(env) {
  const pubkeyRaw = read(env, ENV.UPDATER_PUBKEY);
  const endpointsRaw = read(env, ENV.UPDATER_ENDPOINTS);
  const thumbprintRaw = read(env, ENV.SIGN_THUMBPRINT);
  const timestampRaw = read(env, ENV.SIGN_TIMESTAMP_URL);
  const hasPrivateKey = read(env, ENV.SIGNING_PRIVATE_KEY) !== undefined;
  const updaterConfig = resolveUpdaterConfig(env, {});

  if (pubkeyRaw === undefined && endpointsRaw !== undefined) {
    throw new OverlayError('incomplete-updater', ENV.UPDATER_PUBKEY, 'is required when the other updater variable is set');
  }
  if (pubkeyRaw !== undefined && !updaterConfig.enabled) {
    throw new OverlayError('incomplete-updater', ENV.UPDATER_ENDPOINTS, `is required when the other updater variable is set (or set a valid ${REPOSITORY_ENV} to use GitHub Releases)`);
  }
  if (timestampRaw !== undefined && thumbprintRaw === undefined) {
    throw new OverlayError('incomplete-signing', ENV.SIGN_THUMBPRINT, 'is required when a timestamp server is configured');
  }

  const warnings = [];
  const overlay = { bundle: { createUpdaterArtifacts: false } };
  const updaterConfigured = pubkeyRaw !== undefined;
  if (updaterConfigured) {
    const pubkey = validatePubkey(pubkeyRaw);
    const endpoints = parseEndpoints(updaterConfig.endpoints.join(','));
    overlay.plugins = { updater: { pubkey, endpoints, windows: { installMode: 'passive' } } };
    if (hasPrivateKey) {
      overlay.bundle.createUpdaterArtifacts = true;
    } else {
      warnings.push(`${ENV.SIGNING_PRIVATE_KEY} is not set: no update artifacts (.sig) will be generated, so the configured updater cannot verify an update`);
    }
  }
  if (thumbprintRaw !== undefined) {
    const windows = { certificateThumbprint: validateThumbprint(thumbprintRaw), digestAlgorithm: 'sha256' };
    if (timestampRaw !== undefined) {
      windows.timestampUrl = validateTimestampUrl(timestampRaw);
      windows.tsp = true;
    }
    overlay.bundle.windows = windows;
  }
  const summary = {
    signed: thumbprintRaw !== undefined,
    updater: updaterConfigured ? 'configured' : 'disabled',
    updaterArtifacts: overlay.bundle.createUpdaterArtifacts,
    warnings,
  };
  if (updaterConfigured) summary.endpointsSource = updaterConfig.endpointsSource;
  return { overlay, summary };
}

export function renderOverlay(overlay) {
  return `${JSON.stringify(overlay, null, 2)}\n`;
}

function describe(summary) {
  return [
    `signing: ${summary.signed ? 'certificate thumbprint configured' : 'UNSIGNED (no certificate configured)'}`,
    `updater: ${summary.updater === 'configured' ? 'configured' : 'disabled (no public key and endpoints configured)'}`,
    `update artifacts: ${summary.updaterArtifacts ? 'generated' : 'not generated'}`,
    ...summary.warnings.map((warning) => `warning: ${warning}`),
  ];
}

function main(argv) {
  let out;
  for (let index = 0; index < argv.length; index += 1) {
    if (argv[index] !== '--out' || argv[index + 1] === undefined || argv[index + 1].startsWith('--')) {
      console.error('usage: node scripts/release/overlay.mjs --out <file>');
      return 2;
    }
    out = argv[index + 1];
    index += 1;
  }
  if (out === undefined) {
    console.error('usage: node scripts/release/overlay.mjs --out <file>');
    return 2;
  }
  let result;
  try {
    result = buildOverlay(process.env);
  } catch (error) {
    if (!(error instanceof OverlayError)) throw error;
    console.error(`overlay: ${error.message}`);
    return 2;
  }
  mkdirSync(dirname(resolve(out)), { recursive: true });
  writeFileSync(out, renderOverlay(result.overlay));
  for (const line of describe(result.summary)) console.log(line);
  return 0;
}

export { describe as describeSummary };

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exitCode = main(process.argv.slice(2));
}
