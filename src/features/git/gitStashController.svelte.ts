import { createLatest } from '../../lib/latest';
import type { StackGitStashes, StackGitStashFile, StackGitStatus } from '../../lib/stackPopup';
import type { GitApi } from './gitApi';
import { errorText, normalizeRef } from './gitFormat';
import type { GitDiffController } from './gitDiffController.svelte';
import type { GitPanelCore } from './gitPanelCore.svelte';

type StashFile = StackGitStashFile & { additions?: number; deletions?: number };

/** Stash list, the files of the expanded stash and the diff of the expanded file, plus stash actions. */
export class GitStashController {
  entries = $state.raw<StackGitStashes['entries']>([]);
  files = $state.raw<StashFile[]>([]);
  filesLoading = $state(false);
  filesError = $state('');
  selectedRef = $state('');
  selectedFilePath = $state('');
  message = $state('');

  private readonly filesLatest = createLatest();

  constructor(
    private readonly core: GitPanelCore,
    private readonly api: GitApi,
    private readonly diff: GitDiffController
  ) {}

  reset() {
    this.entries = [];
    this.selectedRef = '';
    this.selectedFilePath = '';
  }

  /** Collapse the expanded stash and forget its files. */
  clearSelection() {
    this.selectedRef = '';
    this.files = [];
    this.filesLoading = false;
    this.filesError = '';
  }

  /** Keep the selection on a stash that exists; fall back to the first, or clear everything when there is none. */
  ensureSelection() {
    const availableRefs = new Set(this.entries.map((entry) => normalizeRef(entry)));
    if (this.selectedRef && availableRefs.has(this.selectedRef)) return this.selectedRef;
    this.selectedRef = this.entries[0] ? normalizeRef(this.entries[0]) : '';
    if (!this.selectedRef) {
      this.files = [];
      this.filesLoading = false;
      this.filesError = '';
      this.selectedFilePath = '';
      this.diff.close();
    }
    return this.selectedRef;
  }

  async refresh() {
    const latest = this.core.latest.view;
    const token = latest.begin();
    const folder = this.core.folderPath;
    if (!this.core.status || !folder) return;
    this.core.viewLoading = true;
    try {
      const next = await this.api.stackGitStashes(folder);
      if (!this.core.fresh(latest, token, folder)) return;
      this.entries = next.entries;
      const selected = this.ensureSelection();
      if (!selected) return;
      await this.refreshFiles();
    } catch (error) {
      if (this.core.fresh(latest, token, folder)) this.core.errorMessage = errorText(error, 'Git stashes unavailable');
    } finally {
      if (this.core.fresh(latest, token, folder)) this.core.viewLoading = false;
    }
  }

  async refreshFiles() {
    const folder = this.core.folderPath;
    const selectedRef = this.ensureSelection();
    const entry = this.entries.find((item) => normalizeRef(item) === selectedRef) ?? null;
    if (!entry) {
      this.files = [];
      this.filesError = '';
      this.filesLoading = false;
      this.selectedFilePath = '';
      this.diff.close();
      return;
    }

    const ref = normalizeRef(entry);
    const token = this.filesLatest.begin();
    const current = () => this.filesLatest.isCurrent(token) && folder === this.core.folderPath && ref === this.selectedRef;
    this.filesLoading = true;
    this.filesError = '';
    this.selectedFilePath = '';
    this.diff.close();
    try {
      const result = await this.api.stackGitStashFiles(folder, ref);
      if (!current()) return;
      this.files = result.files ?? [];
      this.filesError = this.files.length ? '' : 'No files changed in stash.';
    } catch (error) {
      if (current()) {
        this.files = [];
        this.filesError = errorText(error, 'Stash files unavailable');
      }
    } finally {
      if (current()) this.filesLoading = false;
    }
  }

  /** Expand a stash, or collapse it when it is already expanded. */
  select(stashRef: string) {
    if (this.selectedRef === stashRef) {
      this.clearSelection();
      this.selectedFilePath = '';
      this.diff.close();
      return;
    }
    this.selectedRef = stashRef;
    this.selectedFilePath = '';
    this.files = [];
    this.filesError = '';
    this.core.detach(this.refreshFiles(), 'Stash files unavailable');
  }

  selectFile(path: string) {
    if (this.selectedFilePath === path) {
      this.selectedFilePath = '';
      this.diff.close();
      return;
    }
    this.selectedFilePath = path;
    this.core.detach(this.loadFileDiff(path), 'Diff unavailable');
  }

  private async loadFileDiff(path: string) {
    const stashRef = this.selectedRef;
    if (!stashRef || !path) return;
    await this.diff.loadFile(
      (folder) => this.api.stackGitStashFileDiff(folder, stashRef, path),
      path,
      () => this.selectedRef === stashRef && this.selectedFilePath === path
    );
  }

  async stashChanges() {
    const currentStatus: StackGitStatus | null = this.core.status;
    if (!currentStatus || this.core.gitMutationBlocked) return;
    await this.core.runOperation('Stashing', 'Stashed', 'Stash failed', async () => {
      const result = await this.api.stackGitStash(
        this.core.folderPath,
        this.message.trim() || 'WIP',
        currentStatus.entries.some((entry) => entry.status === 'untracked')
      );
      this.message = '';
      return result;
    });
  }

  async apply(stashRef: string) {
    if (!stashRef || this.core.gitMutationBlocked) return;
    await this.core.runOperation('Applying stash', 'Applied stash', 'Stash apply failed', () =>
      this.api.stackGitStashApply(this.core.folderPath, stashRef)
    );
  }

  pop(stashRef: string) {
    if (!stashRef || this.core.gitMutationBlocked) return;
    this.core.openConfirm({ kind: 'stash-pop', title: 'Pop stash?', message: 'Pop applies the stash and removes it from the list.', stashRef });
  }

  drop(stashRef: string) {
    if (!stashRef || this.core.gitMutationBlocked) return;
    this.core.openConfirm({ kind: 'stash-drop', title: 'Drop stash?', message: 'Drop removes this stash permanently.', stashRef });
  }

  confirmPop(stashRef: string) {
    return this.core.runOperation('Popping stash', 'Popped stash', 'Stash pop failed', () =>
      this.api.stackGitStashPop(this.core.folderPath, stashRef)
    );
  }

  confirmDrop(stashRef: string) {
    return this.core.runOperation('Dropping stash', 'Dropped stash', 'Stash drop failed', () =>
      this.api.stackGitStashDrop(this.core.folderPath, stashRef)
    );
  }
}
