import {
  getBoundedStackGitDiffLines,
  MAX_RENDERED_DIFF_LINES,
  parseStackGitUnifiedDiffRows,
  stackGitDiffGutterWidth
} from '../../lib/stackGitPanelState';
import type { StackGitDiff, StackGitFileStatus } from '../../lib/stackPopup';
import type { GitApi } from './gitApi';
import { errorText } from './gitFormat';
import type { GitPanelCore } from './gitPanelCore.svelte';

/**
 * The one diff shown by the panel (a changes drawer, a commit file or a stash file).
 * Every load is latest-wins and bound to the folder it was requested for: a response for a
 * folder that is no longer shown, or that a newer load replaced, publishes nothing and
 * cannot clear the newer load's spinner.
 */
export class GitDiffController {
  text = $state('');
  title = $state('');
  drawerOpen = $state(false);
  drawerStaged = $state(false);
  loading = $state(false);
  error = $state('');

  /** Parsed lazily: nothing is parsed until a diff view reads it. */
  rows = $derived(
    parseStackGitUnifiedDiffRows(getBoundedStackGitDiffLines(this.text || 'Loading diff...', MAX_RENDERED_DIFF_LINES))
  );
  gutterWidth = $derived(stackGitDiffGutterWidth(this.rows));

  constructor(private readonly core: GitPanelCore, private readonly api: GitApi) {}

  /** Load the working-tree diff of one path into the changes drawer. */
  async load(target: string, staged = false, statusKind: StackGitFileStatus['status'] | null = null) {
    const latest = this.core.latest.diff;
    const token = latest.begin();
    const folder = this.core.folderPath;
    this.loading = true;
    this.text = '';
    if (statusKind === 'untracked' && !staged) {
      this.text = 'Preview unavailable until staged.';
      this.loading = false;
      return;
    }
    try {
      const result = await this.api.stackGitDiff(folder, target, staged);
      if (!this.core.fresh(latest, token, folder)) return;
      this.text = normalizeDiffResult(result) || 'No diff content.';
    } catch (error) {
      if (this.core.fresh(latest, token, folder)) this.text = errorText(error, 'Diff unavailable');
    } finally {
      if (this.core.fresh(latest, token, folder)) this.loading = false;
    }
  }

  /**
   * Load a commit-file or stash-file diff. `stillSelected` re-checks the caller's selection after the
   * await, because the user may have collapsed or switched the row while the request was in flight.
   */
  async loadFile(
    fetchDiff: (folder: string) => Promise<Pick<StackGitDiff, 'content'> | null | undefined>,
    path: string,
    stillSelected: () => boolean
  ) {
    const latest = this.core.latest.diff;
    const token = latest.begin();
    const folder = this.core.folderPath;
    this.loading = true;
    this.error = '';
    try {
      const result = await fetchDiff(folder);
      if (!this.core.fresh(latest, token, folder) || !stillSelected()) return;
      this.text = result?.content ?? '';
      this.title = path;
      this.error = '';
      if (!this.text) this.text = 'No diff content.';
    } catch (error) {
      if (this.core.fresh(latest, token, folder) && stillSelected()) {
        this.error = errorText(error, 'Diff unavailable');
        this.text = 'No diff content.';
      }
    } finally {
      if (this.core.fresh(latest, token, folder)) this.loading = false;
    }
  }

  /** Abandon the current load (its result will be dropped) without touching the drawer. */
  invalidate() {
    this.core.latest.diff.retire();
  }

  /** Drop the shown text only; an in-flight load for a still-selected row may refill it. */
  clearText() {
    this.text = '';
  }

  close() {
    this.core.latest.diff.retire();
    this.drawerOpen = false;
    this.loading = false;
    this.text = '';
    this.title = '';
  }
}

function normalizeDiffResult(result: StackGitDiff | null | undefined) {
  return result?.content ?? '';
}
