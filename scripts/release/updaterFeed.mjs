// The static update feed (`latest.json`) the Tauri updater reads from its endpoint. Generated only when a SIGNED update
// artifact (the installer's `.sig`) exists and the https base URL the installer will be served from is configured; it is
// deterministic (no timestamp unless one is passed in) and carries no secret: the signature is the public `.sig` text.
//
//   { "version", "notes", ["pub_date" (only when builtAt is passed)], "platforms": { "windows-x86_64": { "signature", "url" } } }
// The signature is the `.sig` text verbatim (only the final line break is dropped).
import { validateEndpoint } from './overlay.mjs';
import { isStrictSemver } from './version.mjs';

export const BASE_URL_ENV = 'JASONSHELL_UPDATE_BASE_URL';
export const PLATFORM = 'windows-x86_64';

const SIGNATURE = /^[A-Za-z0-9+/]+={0,2}$/;
const RFC3339_UTC = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d{1,3})?Z$/;
const MAX_NOTES = 4096;

export class UpdaterFeedError extends Error {
  constructor(message) {
    super(message);
    this.name = 'UpdaterFeedError';
  }
}

/** The configured base URL without a trailing slash. https only, no credentials, query or fragment. */
export function normalizeBaseUrl(raw) {
  const value = typeof raw === 'string' ? raw.trim().replace(/\/+$/, '') : '';
  const checked = validateEndpoint(value);
  if (!checked.ok || /[?#{}]/.test(value)) {
    throw new UpdaterFeedError(`${BASE_URL_ENV} must be an https URL without credentials, query, fragment or placeholders`);
  }
  return value;
}

export function buildUpdaterFeed({ version, installerName, signature, baseUrl, notes = '', builtAt }) {
  if (!isStrictSemver(version)) throw new UpdaterFeedError(`invalid version ${JSON.stringify(version)}`);
  if (typeof installerName !== 'string' || !/^[A-Za-z0-9._-]+$/.test(installerName)) throw new UpdaterFeedError('invalid installer file name');
  const trimmed = typeof signature === 'string' ? signature.replace(/\r?\n$/, '') : '';
  if (trimmed === '' || trimmed.length > 4096 || !SIGNATURE.test(trimmed)) throw new UpdaterFeedError('the update signature must be the single-line base64 text of the .sig file');
  if (typeof notes !== 'string' || notes.length > MAX_NOTES) throw new UpdaterFeedError(`notes must be text of at most ${MAX_NOTES} characters`);
  if (builtAt !== undefined && (typeof builtAt !== 'string' || !RFC3339_UTC.test(builtAt) || Number.isNaN(Date.parse(builtAt)))) throw new UpdaterFeedError('builtAt must be an RFC 3339 UTC timestamp');
  const feed = { version, notes };
  if (builtAt !== undefined) feed.pub_date = builtAt;
  feed.platforms = { [PLATFORM]: { signature: trimmed, url: `${normalizeBaseUrl(baseUrl)}/${encodeURIComponent(installerName)}` } };
  return feed;
}

export const renderUpdaterFeed = (feed) => `${JSON.stringify(feed, null, 2)}\n`;
