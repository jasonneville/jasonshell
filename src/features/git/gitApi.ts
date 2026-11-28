import * as stackPopup from '../../lib/stackPopup';

/** The IPC surface the Git panel uses. Controllers take it by constructor so tests can inject fakes. */
export type GitApi = Pick<
  typeof stackPopup,
  | 'getStackGitStatus'
  | 'stackGitLog'
  | 'stackGitBranches'
  | 'stackGitStashes'
  | 'stackGitDiff'
  | 'stackGitCommitFiles'
  | 'stackGitCommitFileDiff'
  | 'stackGitStashFiles'
  | 'stackGitStashFileDiff'
  | 'stackGitAddPaths'
  | 'stackGitUnstagePaths'
  | 'stackGitRevertPaths'
  | 'stackGitCommit'
  | 'stackGitFetch'
  | 'stackGitPull'
  | 'stackGitPush'
  | 'stackGitCheckoutBranch'
  | 'stackGitCreateBranch'
  | 'stackGitDeleteBranch'
  | 'stackGitStash'
  | 'stackGitStashApply'
  | 'stackGitStashPop'
  | 'stackGitStashDrop'
  | 'stackGitIgnorePath'
  | 'trustStackGitRepository'
>;

export const defaultGitApi: GitApi = stackPopup;
