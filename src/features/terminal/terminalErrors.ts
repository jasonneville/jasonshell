export function errorMessage(error: unknown, fallback: string): string {
  if (error instanceof Error && error.message) return error.message;
  if (typeof error === 'string' && error) return error;
  return fallback;
}

/** Logs a rejection of a fire-and-forget terminal call so it never escapes as an unhandled rejection. */
export function reportTerminalError(context: string, error: unknown): void {
  console.error(`[jasonshell] ${context}`, error);
}
