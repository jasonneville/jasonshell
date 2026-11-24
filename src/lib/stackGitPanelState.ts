import type { StackGitFileStatus, StackGitStatus } from './stackPopup';

/** Rows rendered for one diff before the unified view truncates (the notice row is appended after these). */
export const MAX_RENDERED_DIFF_LINES = 4_000;
/** Fixed row height (px) of a windowed diff row; the virtual diff CSS pins the same value. */
export const STACK_GIT_DIFF_ROW_HEIGHT = 20;
/** Diffs up to this many rows render in full; longer ones window their rows. */
export const STACK_GIT_DIFF_VIRTUAL_THRESHOLD = 400;

export type PendingChangeRow<T extends { path: string }> = {
  folderPath: string;
  visitEpoch: number;
  originalEntry: T;
  optimisticEntry: T;
  originalIndex: number;
  requestId: number;
};

export type RowOperationDisplay = {
  state: 'active' | 'success' | 'error';
  label: string;
  detail: string;
};

export function reconcilePendingChangeRows<T extends { path: string }>(entries: T[], pendingRows: PendingChangeRow<T>[]) {
  const pendingByPath = new Map(pendingRows.map((pending) => [pending.optimisticEntry.path, pending]));
  const reconciled = entries.map((entry) => pendingByPath.get(entry.path)?.optimisticEntry ?? entry);
  const missing = pendingRows
    .filter((pending) => !entries.some((entry) => entry.path === pending.optimisticEntry.path))
    .sort((left, right) => left.originalIndex - right.originalIndex || left.requestId - right.requestId);
  for (const pending of missing) {
    reconciled.splice(Math.min(Math.max(pending.originalIndex, 0), reconciled.length), 0, pending.optimisticEntry);
  }
  return reconciled;
}

export function restorePendingChangeRow<T extends { path: string }>(entries: T[], pending: PendingChangeRow<T>) {
  const existingIndex = entries.findIndex((entry) => entry.path === pending.originalEntry.path);
  if (existingIndex >= 0) return entries.map((entry, index) => index === existingIndex ? pending.originalEntry : entry);
  const restored = [...entries];
  restored.splice(Math.min(Math.max(pending.originalIndex, 0), restored.length), 0, pending.originalEntry);
  return restored;
}

export function settleRowOperationDisplay(
  current: RowOperationDisplay,
  outcome: 'success' | 'error',
  detail: string,
  label: string
): RowOperationDisplay {
  if (outcome === 'success' && current.state === 'error') return current;
  return { state: outcome, label, detail: outcome === 'error' ? detail : '' };
}

export function mutationBelongsToFolder(mutation: { folderPath: string }, folderPath: string) {
  return mutation.folderPath === folderPath;
}

export function mutationBelongsToVisit(
  mutation: { folderPath: string; visitEpoch: number },
  folderPath: string,
  visitEpoch: number
) {
  return mutation.folderPath === folderPath && mutation.visitEpoch === visitEpoch;
}

export function mutationOwnsPendingState<T>(pending: { get(key: string): T | undefined }, key: string, mutation: T) {
  return pending.get(key) === mutation;
}

export type StackGitIgnoreChoice = { relativePath: string; absolutePath: string; kind: 'folder' | 'file' };

export function canStackGitIgnoreEntry(entry: { status: string; unstaged: boolean }) {
  return entry.status === 'untracked' && entry.unstaged;
}

export function stackGitIgnoreChoices(repositoryRoot: string, relativePath: string): StackGitIgnoreChoice[] {
  const segments = relativePath.replaceAll('\\', '/').split('/').filter(Boolean);
  if (!repositoryRoot || !segments.length || segments.some((segment) => segment === '.' || segment === '..')) return [];
  const separator = repositoryRoot.includes('\\') ? '\\' : '/';
  const root = repositoryRoot.replace(/[\\/]+$/, '');
  return segments.map((_, index) => ({
    relativePath: segments.slice(0, index + 1).join('/'),
    absolutePath: `${root}${separator}${segments.slice(0, index + 1).join(separator)}`,
    kind: index === segments.length - 1 ? 'file' : 'folder'
  }));
}

/** Gutter width in `ch`, at least 3. A reducing loop: spreading thousands of rows into Math.max overflows the argument limit. */
export function stackGitDiffGutterWidth(rows: readonly { oldLineNumber: number | ''; newLineNumber: number | '' }[]) {
  let width = 3;
  for (const row of rows) {
    width = Math.max(width, String(row.oldLineNumber).length, String(row.newLineNumber).length);
  }
  return `${width}ch`;
}

export type StackGitDiffRowKind = 'meta' | 'hunk' | 'addition' | 'deletion' | 'context' | 'empty';

export type StackGitDiffRow = {
  kind: StackGitDiffRowKind;
  text: string;
  prefix: string;
  body: string;
  oldLineNumber: number | '';
  newLineNumber: number | '';
};

export type StackGitEntryGroup = {
  staged: StackGitFileStatus[];
  unstaged: StackGitFileStatus[];
  stagedCount: number;
  unstagedCount: number;
  totalCount: number;
};

export type StackGitDiscardConfirmation = {
  blocked: boolean;
  title: string;
  message: string;
  paths: string[];
};

export function groupStackGitEntries(entries: readonly StackGitFileStatus[]): StackGitEntryGroup {
  const staged: StackGitFileStatus[] = [];
  const unstaged: StackGitFileStatus[] = [];
  for (const entry of entries) {
    if (entry.staged) staged.push(entry);
    if (entry.unstaged) unstaged.push(entry);
  }
  return {
    staged,
    unstaged,
    stagedCount: staged.length,
    unstagedCount: unstaged.length,
    totalCount: staged.length + unstaged.length
  };
}

export function canStageGitSelection(selection: readonly StackGitFileStatus[]) {
  return selection.some((entry) => entry.unstaged);
}

export function canUnstageGitSelection(selection: readonly StackGitFileStatus[]) {
  return selection.some((entry) => entry.staged);
}

export function canCommitGitStatus(status: StackGitStatus | null | undefined) {
  if (!status) {
    return false;
  }
  return status.entries.some((entry) => entry.staged) && status.conflicts === 0;
}

export function canDiscardGitSelection(selection: readonly StackGitFileStatus[]) {
  return selection.length > 0 && selection.every((entry) => entry.unstaged && entry.status !== 'untracked');
}

export function confirmStackGitDiscard(selection: readonly StackGitFileStatus[]): StackGitDiscardConfirmation | null {
  if (!selection.length) {
    return null;
  }

  const untracked = selection.filter((entry) => entry.status === 'untracked');
  if (untracked.length) {
    return {
      blocked: true,
      title: 'Untracked files cannot be discarded',
      message: 'Stage, delete, or stash untracked files first.',
      paths: untracked.map((entry) => entry.path)
    };
  }

  if (!canDiscardGitSelection(selection)) {
    return null;
  }

  const count = selection.length;
  return {
    blocked: false,
    title: count === 1 ? 'Discard selected file?' : `Discard ${count} selected files?`,
    message: 'This reverts working-tree changes and cannot be undone.',
    paths: selection.map((entry) => entry.path)
  };
}

export function getBoundedStackGitDiffLines(text: string, limit: number): string[] {
  const retainedLimit = Number.isFinite(limit) ? Math.max(0, Math.floor(limit)) : 4000;
  const lines: string[] = [];
  let start = 0;
  let total = 0;
  // Count the whole input, but never materialize discarded line strings.
  while (true) {
    const newline = text.indexOf('\n', start);
    total += 1;
    if (lines.length < retainedLimit) {
      const end = newline < 0 ? text.length : newline;
      const contentEnd = newline >= 0 && end > start && text.charCodeAt(end - 1) === 13 ? end - 1 : end;
      lines.push(text.slice(start, contentEnd));
    }
    if (newline < 0) break;
    start = newline + 1;
  }
  if (total > retainedLimit) {
    lines.push(`Diff truncated after ${retainedLimit.toLocaleString()} lines (${total.toLocaleString()} total).`);
  }
  return lines;
}

export function parseStackGitUnifiedDiffRows(lines: readonly string[]): StackGitDiffRow[] {
  const rows: StackGitDiffRow[] = [];
  let oldLineNumber: number | '' = '';
  let newLineNumber: number | '' = '';
  let inHunk = false;

  const blankRow = (line: string, kind: StackGitDiffRowKind): StackGitDiffRow => ({
    kind,
    text: line,
    prefix: kind === 'hunk' ? line.slice(0, 2) || '@@' : '',
    body: kind === 'meta' ? line : kind === 'hunk' ? line.slice(2) : line.slice(1),
    oldLineNumber: '',
    newLineNumber: ''
  });

  for (const line of lines) {
    if (!line) {
      rows.push({ kind: 'empty', text: '', prefix: '', body: '', oldLineNumber: '', newLineNumber: '' });
      continue;
    }

    if (line.startsWith('@@')) {
      const match = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(line);
      if (match) {
        oldLineNumber = Number(match[1]);
        newLineNumber = Number(match[3]);
        inHunk = true;
      } else {
        oldLineNumber = '';
        newLineNumber = '';
        inHunk = false;
      }
      continue;
    }

    const isFileBoundary = line.startsWith('diff --') || line.startsWith('Binary files ') || line === 'GIT binary patch';
    const isFileMarker = !inHunk && (line.startsWith('+++ ') || line.startsWith('--- '));
    const isMeta = isFileMarker || isFileBoundary || line.startsWith('index ') || line.startsWith('new file mode') || line.startsWith('deleted file mode') || line.startsWith('similarity index') || line.startsWith('dissimilarity index') || line.startsWith('rename from') || line.startsWith('rename to') || line.startsWith('copy from') || line.startsWith('copy to') || line.startsWith('old mode') || line.startsWith('new mode') || /^literal \d+$/.test(line) || /^delta \d+$/.test(line) || line.startsWith('\\ No newline at end of file') || line.startsWith('Diff truncated after ');
    if (isMeta) {
      if (isFileBoundary) {
        oldLineNumber = '';
        newLineNumber = '';
        inHunk = false;
      }
      const isVisibleNotice = line.startsWith('Binary files ') || line === 'GIT binary patch' || line.startsWith('\\ No newline at end of file') || line.startsWith('Diff truncated after ');
      if (isVisibleNotice) {
        rows.push(blankRow(line, 'meta'));
      }
      continue;
    }

    if (!inHunk) {
      rows.push({ kind: line.startsWith('+') ? 'addition' : line.startsWith('-') ? 'deletion' : line === '' ? 'empty' : 'context', text: line, prefix: line.startsWith('+') || line.startsWith('-') ? line.slice(0, 1) : ' ', body: line.startsWith('+') || line.startsWith('-') ? line.slice(1) : line, oldLineNumber: '', newLineNumber: '' });
      continue;
    }

    if (line.startsWith('+')) {
      rows.push({ kind: 'addition', text: line, prefix: '+', body: line.slice(1), oldLineNumber: '', newLineNumber: newLineNumber === '' ? '' : newLineNumber++ });
      continue;
    }

    if (line.startsWith('-')) {
      rows.push({ kind: 'deletion', text: line, prefix: '-', body: line.slice(1), oldLineNumber: oldLineNumber === '' ? '' : oldLineNumber++, newLineNumber: '' });
      continue;
    }

    rows.push({ kind: 'context', text: line, prefix: ' ', body: line.length > 1 ? line.slice(1) : ' ', oldLineNumber: oldLineNumber === '' ? '' : oldLineNumber++, newLineNumber: newLineNumber === '' ? '' : newLineNumber++ });
  }

  return rows;
}
