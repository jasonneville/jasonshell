/**
 * Backend baseline conflicts (the file changed on disk, during the save, or while opening) come back as
 * the `stale` IPC code and require a fresh baseline; any other save error may be retried.
 */
export function isStackBasicTextSaveConflict(error: unknown): boolean {
  return typeof error === 'object' && error !== null && (error as { code?: unknown }).code === 'stale';
}
