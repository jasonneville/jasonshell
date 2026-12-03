import type { StackGitBranches, StackGitFileStatus, StackGitStashEntry } from '../../lib/stackPopup';

const dateFormatter = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });

export function formatGitDate(value: string | number | null | undefined) {
  if (!value) return '';
  const parsed = typeof value === 'number' ? value : Date.parse(value);
  return Number.isFinite(parsed) ? dateFormatter.format(new Date(parsed)) : String(value);
}

export function operationErrorMessage(error: unknown, fallback: string) {
  if (typeof error === 'string' && error.trim()) return error;
  if (error instanceof Error && error.message) return error.message;
  return fallback;
}

/** Message for a failed read: only real Error instances carry text, anything else gets the fallback. */
export function errorText(error: unknown, fallback: string) {
  return error instanceof Error ? error.message : fallback;
}

export function normalizeOperationOutput(output: string | null | undefined) {
  return output?.trim() ?? '';
}

export function formatOperationOutput(parts: { heading: string; output?: string | null | undefined }[]) {
  return parts
    .map((part) => {
      const output = normalizeOperationOutput(part.output);
      return output ? `${part.heading}\n${output}` : '';
    })
    .filter(Boolean)
    .join('\n\n');
}

export function stackGitPathParts(relativePath: string) {
  const lastSeparator = Math.max(relativePath.lastIndexOf('/'), relativePath.lastIndexOf('\\'));
  return lastSeparator < 0
    ? { directory: '', separator: '', name: relativePath }
    : { directory: relativePath.slice(0, lastSeparator).replaceAll('\\', '/'), separator: '/', name: relativePath.slice(lastSeparator + 1) };
}

export function changeGroupLabel(label: string, count: number) {
  return `${label} (${count} ${count === 1 ? 'file' : 'files'})`;
}

export function gitStatusSymbol(statusKind: StackGitFileStatus['status'] | null | undefined) {
  if (statusKind === 'added') return 'A';
  if (statusKind === 'deleted') return 'D';
  if (statusKind === 'modified') return 'M';
  if (statusKind === 'untracked') return '?';
  return 'M';
}

export function gitStatusLabel(statusKind: StackGitFileStatus['status'] | null | undefined) {
  if (statusKind === 'added') return 'Added';
  if (statusKind === 'deleted') return 'Deleted';
  if (statusKind === 'modified') return 'Modified';
  if (statusKind === 'untracked') return 'Untracked';
  if (statusKind === 'conflict') return 'Conflict';
  return 'Changed';
}

export function statusBadgeClass(kind: StackGitFileStatus['status']) {
  return `stack-git-badge git-status-${kind}`;
}

const commitStatusClasses: Record<string, string> = { A: 'added', D: 'deleted', M: 'modified', R: 'renamed', C: 'copied', T: 'type-changed', U: 'conflict', '?': 'untracked' };
const commitStatusDescriptions: Record<string, string> = { A: 'New file', D: 'Deleted file', M: 'Modified file', R: 'Renamed file', C: 'Copied file', T: 'Type changed', U: 'Conflict', '?': 'Untracked file' };

export function commitFileStatusSymbol(status: string) {
  return status.charAt(0) || 'M';
}

export function commitFileStatusClass(status: string) {
  return `stack-git-badge git-status-${commitStatusClasses[commitFileStatusSymbol(status)] ?? 'modified'}`;
}

export function commitFileStatusDescription(status: string) {
  return commitStatusDescriptions[commitFileStatusSymbol(status)] ?? 'Modified file';
}

export function fileStatLabel(entry: { additions: number; deletions: number }) {
  return `+${entry.additions ?? 0} -${entry.deletions ?? 0}`;
}

export function changeRowStats(entry: StackGitFileStatus, group: 'staged' | 'unstaged') {
  if (group === 'staged') return { additions: entry.stagedAdditions ?? 0, deletions: entry.stagedDeletions ?? 0 };
  return { additions: entry.unstagedAdditions ?? 0, deletions: entry.unstagedDeletions ?? 0 };
}

export function changeGroupFileId(staged: boolean, index: number) {
  return `stack-git-change-group-${staged ? 'staged' : 'unstaged'}-file-${index}`;
}

export function normalizeRef(entry: StackGitStashEntry) {
  return entry.stashRef ?? entry.ref ?? '';
}

export function normalizeStashLabel(entry: StackGitStashEntry) {
  return entry.message ?? entry.ref ?? `stash@{${entry.index}}`;
}

export function normalizeBranchLabel(entry: StackGitBranches['branches'][number]) {
  return entry.name.replace(/^refs\/heads\//, '');
}

export function isCurrentBranch(branch: StackGitBranches['branches'][number], currentBranch: string) {
  return !branch.remote && normalizeBranchLabel(branch) === currentBranch;
}

export function canDiscardEntry(entry: StackGitFileStatus) {
  return entry.status !== 'untracked' && !entry.staged;
}

const CONFIG_KEY_NAMES: Record<string, string> = {
  'core.hookspath': 'core.hooksPath',
  'core.sshcommand': 'core.sshCommand',
  'core.askpass': 'core.askPass'
};

const CONFIG_KEY_EFFECTS: Record<string, string> = {
  'core.hooksPath': 'redirects Git hooks to another folder',
  'core.sshCommand': 'runs a custom SSH program',
  'core.askPass': 'runs a program to ask for credentials',
  'credential.helper': 'runs a credential helper program'
};

/** A name from a reason code, safe to show: no format/control characters (bidi tricks), at most 64 characters. */
function safeReasonName(value: string): string {
  return Array.from(value.replace(/[\p{Cf}\p{Cc}]/gu, '')).slice(0, 64).join('');
}

/** Readable sentence for one backend risk reason code. Reason codes carry no config values or paths. */
export function describeTrustReason(reason: string): string {
  if (reason === 'removableDrive') return 'The repository is on a removable drive.';
  if (reason === 'networkDrive') return 'The repository is on a network drive.';
  if (reason === 'submodules:uninspectable') {
    return 'The repository has submodules that cannot be fully inspected, and some of them may run programs.';
  }
  if (reason === 'submodules:too-many') {
    return 'The repository has too many submodules to inspect, and some of them may run programs.';
  }
  if (reason === 'submodules') {
    return 'The repository contains submodules, whose Git hooks and config can run programs.';
  }
  if (reason.startsWith('hooks:')) return reason === 'hooks:too-many-files'
      ? 'The repository has too many Git hook files to inspect, and some of them will run.'
      : `The repository has a Git hook (${safeReasonName(reason.slice('hooks:'.length))}) that will run.`;
  if (reason.startsWith('config:')) {
    const raw = safeReasonName(reason.slice('config:'.length));
    const key = CONFIG_KEY_NAMES[raw.toLowerCase()] ?? raw;
    const effect = CONFIG_KEY_EFFECTS[key] ?? 'names a program Git may run';
    return `The repository config sets ${key}, which ${effect}.`;
  }
  return 'The repository has other settings that can run programs.';
}

export function describeTrustReasons(reasons: string[]): string {
  const sentences = reasons.map(describeTrustReason);
  return [
    'This Git action can run code the repository controls. Trust it only if you control its contents.',
    ...(sentences.length ? sentences : ['The repository was flagged as risky.'])
  ].join(' ');
}
