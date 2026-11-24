# git-panel lane (StackGitPanel characterization)

Replacement tests: `tests/components/git-panel-changes.test.ts`, `tests/components/git-panel-views.test.ts` (fixture: `tests/support/gitPanelHarness.ts`); existing `stack-git-push.test.ts` / `stack-git-mouse-navigation.test.ts` remain.

| Old test (tests/stackGitPanelRedContract.test.mjs) | Replacement / reason |
| --- | --- |
| destructive discard requires explicit confirmation and never targets untracked files | git-panel-changes: "discard asks for confirmation...", "untracked and staged-only rows offer no discard action", "failed discard..." (pure `confirmStackGitDiscard` still covered by the retained pure-state test) |
| stack git commit push leaves origin validation to native Git and preserves refresh warnings after success | git-panel-changes: "Commit & Push: push failure keeps the commit...", "commit success with a failing parent refresh...", stash default/untracked tests; stack-git-push.test.ts |
| StackGitPanel branch dropdown rows checkout and create branch from selected source ref | git-panel-views: "create branch sends name, checkout=true and chosen source", "clean checkout of a local branch..." |
| StackGitPanel marks local branches checked out in another worktree | git-panel-views: "dropdown groups local and remote branches..." (Other worktree label), "deleting a branch checked out in another worktree..." |
| stack git branches checkout prefers local branch for matching remote tail | git-panel-views: "checking out a remote branch uses the matching local branch name" |
| stack git checkout refreshes changed files and resets dropdown state to the checked out branch | git-panel-views: "clean checkout of a local branch runs immediately..." (status+branches refetch, label, dropdown closes) |
| stack git dropdown current branch uses the same live status source as the header label | git-panel-views: dropdown groups test (current disabled/no delete) + checkout label update |
| stack git dropdown confirms local branch deletion and protects current and remote branches | git-panel-views: "local branch delete confirms...", "failed delete reports the error...", "dropdown groups..." |
| linked-worktree branch deletion confirms once then removes optimistically and forces backend cleanup | git-panel-views: "deleting a branch checked out in another worktree warns and removes the worktree" |
| stack git create branch frontend contract forwards optional source branch | git-panel-views: create branch test asserts exact IPC request incl. sourceBranch |
| StackGitPanel shows sequential operation progress, detailed failures, and expandable output below header | git-panel-changes: commit/push/sync tests (labels, alert, Command output), git-panel-views: busy aria-busy/status test. Gap: transient "Pushing" label between commit and push is not asserted |
