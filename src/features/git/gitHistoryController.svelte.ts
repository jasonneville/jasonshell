import { createLatest } from '../../lib/latest';
import type { StackGitLog } from '../../lib/stackPopup';
import type { GitApi } from './gitApi';
import { errorText } from './gitFormat';
import type { GitDiffController } from './gitDiffController.svelte';
import type { GitPanelCore } from './gitPanelCore.svelte';
import type { StackGitCommitFile } from './types';

const HISTORY_LIMIT = 80;

/** Commit list, the files of the expanded commit, and the diff of the expanded file. */
export class GitHistoryController {
  entries = $state.raw<StackGitLog['entries']>([]);
  files = $state.raw<StackGitCommitFile[]>([]);
  filesLoading = $state(false);
  filesError = $state('');
  selectedHash = $state('');
  selectedFilePath = $state('');

  private readonly filesLatest = createLatest();

  constructor(
    private readonly core: GitPanelCore,
    private readonly api: GitApi,
    private readonly diff: GitDiffController
  ) {}

  reset() {
    this.entries = [];
    this.clearCommit();
  }

  /** Collapse the expanded commit and forget its files. */
  clearCommit() {
    this.selectedHash = '';
    this.selectedFilePath = '';
    this.files = [];
    this.filesLoading = false;
    this.filesError = '';
  }

  async refresh() {
    const latest = this.core.latest.view;
    const token = latest.begin();
    const folder = this.core.folderPath;
    if (!this.core.status || !folder) return;
    this.core.viewLoading = true;
    this.filesError = '';
    try {
      const log = await this.api.stackGitLog(folder, HISTORY_LIMIT);
      if (!this.core.fresh(latest, token, folder)) return;
      this.entries = log.entries;
      if (!this.entries.some((entry) => entry.commitHash === this.selectedHash)) {
        this.selectedHash = '';
        this.selectedFilePath = '';
        this.files = [];
        this.filesLoading = false;
      }
      if (this.selectedHash) await this.refreshFiles();
    } catch (error) {
      if (this.core.fresh(latest, token, folder)) this.core.errorMessage = errorText(error, 'Git history unavailable');
    } finally {
      if (this.core.fresh(latest, token, folder)) this.core.viewLoading = false;
    }
  }

  async refreshFiles() {
    const folder = this.core.folderPath;
    const entry = this.entries.find((item) => item.commitHash === this.selectedHash) ?? null;
    if (!entry) {
      this.files = [];
      this.selectedFilePath = '';
      this.filesLoading = false;
      this.filesError = '';
      return;
    }
    const token = this.filesLatest.begin();
    const current = () => this.filesLatest.isCurrent(token) && folder === this.core.folderPath && entry.commitHash === this.selectedHash;
    this.filesLoading = true;
    this.filesError = '';
    try {
      const result = await this.api.stackGitCommitFiles(folder, entry.commitHash);
      if (!current()) return;
      this.files = result.files;
      if (!this.files.some((file) => file.path === this.selectedFilePath)) this.selectedFilePath = '';
      this.filesError = '';
    } catch (error) {
      if (current()) {
        this.filesError = errorText(error, 'Commit files unavailable');
        this.files = [];
        this.selectedFilePath = '';
      }
    } finally {
      if (current()) this.filesLoading = false;
    }
  }

  /** Expand a commit, or collapse it when it is already expanded. */
  select(commitHash: string) {
    if (this.selectedHash === commitHash) {
      this.selectedHash = '';
      this.selectedFilePath = '';
      this.files = [];
      return;
    }
    this.selectedHash = commitHash;
    this.selectedFilePath = '';
    this.files = [];
    this.filesError = '';
    this.core.detach(this.refreshFiles(), 'Commit files unavailable');
  }

  selectFile(path: string) {
    if (this.selectedFilePath === path) {
      this.diff.invalidate();
      this.selectedFilePath = '';
      this.diff.clearText();
      this.diff.loading = false;
      return;
    }
    this.selectedFilePath = path;
    this.core.detach(this.loadFileDiff(path), 'Diff unavailable');
  }

  private async loadFileDiff(path: string) {
    const commitHash = this.selectedHash;
    if (!commitHash || !path) return;
    await this.diff.loadFile(
      (folder) => this.api.stackGitCommitFileDiff(folder, commitHash, path),
      path,
      () => this.selectedHash === commitHash && this.selectedFilePath === path
    );
  }
}
