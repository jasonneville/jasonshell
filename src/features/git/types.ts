import type { StackGitBranches, StackGitFileStatus, StackGitOperationResult } from '../../lib/stackPopup';

export type StackGitView = 'changes' | 'history' | 'stashes' | 'branches';
export type StackGitConfirmKind = 'discard' | 'stash-pop' | 'stash-drop' | 'checkout' | 'create-branch' | 'delete-branch';
export type StackGitChangeGroup = 'staged' | 'unstaged';
export type StackGitOperationPhase = 'idle' | 'active' | 'success' | 'error';
export type StackGitChangeFilter = StackGitFileStatus['status'] | 'all';

export type StackGitCommitFile = { path: string; relativePath: string; status: string; additions?: number; deletions?: number };
export type StackGitOperationSummary = Pick<StackGitOperationResult, 'summary' | 'output'>;
export type StackGitBranchRow = StackGitBranches['branches'][number] & {
  checkedOutElsewhere?: boolean;
  checkedOutElsewherePath?: string | null;
};

export type PendingGitConfirm = {
  kind: StackGitConfirmKind;
  title: string;
  message: string;
  paths?: string[];
  branchName?: string;
  sourceBranch?: string;
  stashRef?: string;
  force?: boolean;
  removeWorktree?: boolean;
  worktreePath?: string;
};

/** A refused-for-trust Git action waiting on the user's decision (SEC-03). Never carries the raw error. */
export type PendingGitTrust = {
  folder: string;
  token: string;
  reasons: string[];
  /** Operation label used if trusting fails (for example "Pushing"). */
  label: string;
  /** Re-runs the refused action once after trust is recorded. */
  retry: () => Promise<void>;
};

/** What the surrounding Stack popup hands the panel. Getters, so every read sees the live prop value. */
export type GitPanelHost = {
  folderPath(): string;
  initialChangeFilter(): StackGitChangeFilter;
  onClose(): void;
  onRefresh(): void;
};
