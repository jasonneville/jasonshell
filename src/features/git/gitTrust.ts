import { hasIpcCode } from '../../ipc/invoke';

export type RepositoryTrustRequest = { token: string; reasons: string[] };

/** The SEC-03 denial: `unauthorized` with `details.kind === 'repositoryTrustRequired'` and a token. */
export function repositoryTrustRequest(error: unknown): RepositoryTrustRequest | null {
  if (!hasIpcCode(error, 'unauthorized')) return null;
  const details = (error as { details?: Record<string, string> }).details;
  if (details?.kind !== 'repositoryTrustRequired' || !details.trustToken) return null;
  return { token: details.trustToken, reasons: (details.reasons ?? '').split('\n').map((reason) => reason.trim()).filter(Boolean) };
}
