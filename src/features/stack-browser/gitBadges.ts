import type { StackGitFileStatusKind, StackGitStatus } from '../../lib/stackPopup';

export type StackGitStatusFilter = StackGitFileStatusKind | 'all';

export function stackGitStatusSymbol(status: StackGitFileStatusKind | null | undefined): string | null {
  if (status === 'added') return 'A';
  if (status === 'deleted') return 'D';
  if (status === 'modified') return 'M';
  if (status === 'untracked') return '?';
  if (status === 'conflict') return 'M';
  return null;
}

export function stackGitStatusLabel(status: StackGitFileStatusKind | null | undefined): string {
  if (status === 'added') return 'Added';
  if (status === 'deleted') return 'Deleted';
  if (status === 'modified') return 'Modified';
  if (status === 'untracked') return 'Untracked';
  if (status === 'conflict') return 'Conflict';
  return '';
}

export type StackGitSummaryPart = { status: StackGitFileStatusKind; label: string; title: string };

export function stackGitSummaryParts(status: StackGitStatus | null): StackGitSummaryPart[] {
  if (!status) return [];
  const parts: StackGitSummaryPart[] = [];
  if (status.added) parts.push({ status: 'added', label: `+${status.added}`, title: `${status.added} added` });
  if (status.modified) parts.push({ status: 'modified', label: `M${status.modified}`, title: `${status.modified} modified` });
  if (status.deleted) parts.push({ status: 'deleted', label: `-${status.deleted}`, title: `${status.deleted} deleted` });
  if (status.untracked) parts.push({ status: 'untracked', label: `?${status.untracked}`, title: `${status.untracked} untracked` });
  if (status.conflicts) {
    parts.push({ status: 'conflict', label: `!${status.conflicts}`, title: `${status.conflicts} conflict${status.conflicts === 1 ? '' : 's'}` });
  }
  return parts;
}

export function stackGitSummaryAriaLabel(status: StackGitStatus): string {
  return `Git ${status.branch} ${stackGitSummaryParts(status).map((part) => part.title).join(', ') || 'clean'}`;
}
