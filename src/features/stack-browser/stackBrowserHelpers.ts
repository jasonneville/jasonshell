import type { StackEntry } from '../../lib/stackPopup';

/** Extensions the Stack Browser opens in its built-in basic text editor. */
export const STACK_BASIC_TEXT_EXTENSIONS: ReadonlySet<string> = new Set([
  'txt', 'md', 'json', 'js', 'ts', 'svelte', 'css', 'html', 'xml', 'yml', 'yaml', 'csv', 'log'
]);

export function isStackBasicTextFile(path: string): boolean {
  const filename = path.split(/[\\/]/).at(-1) ?? '';
  const extensionIndex = filename.lastIndexOf('.');
  if (extensionIndex <= 0 || extensionIndex === filename.length - 1) return false;
  return STACK_BASIC_TEXT_EXTENSIONS.has(filename.slice(extensionIndex + 1).toLocaleLowerCase());
}

/** Case/prefix-insensitive key used to detect the same dropped path arriving from HTML and native drops. */
export function stackDropPathKey(path: string): string {
  return path.replace(/\//g, '\\').replace(/^\\\\\?\\UNC\\/i, '\\\\').replace(/^\\\\\?\\/, '')
    .replace(/\\+$/, '').toLowerCase();
}

export function operationErrorMessage(error: unknown, fallback: string): string {
  if (typeof error === 'string' && error.trim()) return error;
  if (error instanceof Error && error.message) return error.message;
  return fallback;
}

/** `.zip` or `.rar` file entries can be extracted (7-Zip handles both). */
export function stackArchiveEntry(entry: StackEntry | null | undefined): StackEntry | null {
  if (!entry || entry.entryType !== 'File' || !/\.(zip|rar)$/i.test(entry.name)) return null;
  return entry;
}

/** Only `.zip` can use the built-in extractor. */
export function stackZipArchiveEntry(entry: StackEntry | null | undefined): StackEntry | null {
  const archive = stackArchiveEntry(entry);
  return archive && /\.zip$/i.test(archive.name) ? archive : null;
}

/** Folder the "Copy Containing Folder" action refers to for the selection. */
export function stackSelectedDirectoryPath(
  entry: StackEntry | null | undefined,
  currentPath: string,
  parentOf: (path: string) => string
): string {
  if (!entry) return currentPath;
  if (entry.entryType === 'Folder') return entry.path;
  return parentOf(entry.path) || currentPath;
}
