// Behaviour tests for the Git panel controllers (src/features/git), driven through injected fake IPC.
// They replace the legacy text guards over loadDiff/refreshHistoryFiles/loadHistoryFileDiff/refreshStashDiff/loadStashFileDiff:
// a folder change while any of those requests is in flight must publish nothing and must not clear the new folder's spinner.
import { describe, expect, it, vi, type Mock } from 'vitest';
import type { GitApi } from '../../src/features/git/gitApi';
import { GitPanelController } from '../../src/features/git/gitPanelController.svelte';
import { stackGitDiffGutterWidth, parseStackGitUnifiedDiffRows } from '../../src/lib/stackGitPanelState';
import type { StackGitFileStatus, StackGitStatus } from '../../src/lib/stackPopup';

const A = 'C:\\repo-a';
const B = 'C:\\repo-b';

function deferred<T = unknown>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

const file = (name: string, extra: Partial<StackGitFileStatus> = {}): StackGitFileStatus => ({
  path: `${A}\\${name}`, relativePath: name, status: 'modified', staged: false, unstaged: true, ...extra
});
const statusOf = (entries: StackGitFileStatus[]): StackGitStatus => ({
  repositoryRoot: A, branch: 'main', modified: entries.length, added: 0, deleted: 0, untracked: 0, conflicts: 0, entries
});
const diffOf = (content: string) => ({ repositoryRoot: A, path: '', staged: false, content });

function setup(entries: StackGitFileStatus[] = [file('a.txt')], overrides: Partial<Record<keyof GitApi, unknown>> = {}) {
  let folder = A;
  const api = {
    getStackGitStatus: vi.fn(async () => statusOf(entries)),
    stackGitDiff: vi.fn(async () => diffOf('+x')),
    stackGitLog: vi.fn(async () => ({ repositoryRoot: A, entries: [{ commitHash: 'c1', shortHash: 'c1', subject: 's', authorName: 'a', authoredAt: '' }] })),
    stackGitCommitFiles: vi.fn(async () => ({ repositoryRoot: A, commitHash: 'c1', files: [{ path: 'f.txt', relativePath: 'f.txt', status: 'M' }] })),
    stackGitCommitFileDiff: vi.fn(async () => ({ repositoryRoot: A, commitHash: 'c1', path: 'f.txt', content: '+c' })),
    stackGitStashes: vi.fn(async () => ({ repositoryRoot: A, entries: [{ ref: 'stash@{0}', index: 0, message: 'wip', branch: 'main' }] })),
    stackGitStashFiles: vi.fn(async () => ({ repositoryRoot: A, stashRef: 'stash@{0}', files: [{ path: 's.txt', relativePath: 's.txt', status: 'M' }] })),
    stackGitStashFileDiff: vi.fn(async () => ({ repositoryRoot: A, stashRef: 'stash@{0}', path: 's.txt', content: '+s' })),
    stackGitBranches: vi.fn(async () => ({ repositoryRoot: A, currentBranch: 'main', branches: [] })),
    stackGitAddPaths: vi.fn(async () => ({ repositoryRoot: A, summary: 'ok', output: '' })),
    stackGitUnstagePaths: vi.fn(async () => ({ repositoryRoot: A, summary: 'ok', output: '' })),
    ...overrides
  } as unknown as { [K in keyof GitApi]: GitApi[K] & Mock };
  const panel = new GitPanelController(
    { folderPath: () => folder, initialChangeFilter: () => 'all', onClose: () => {}, onRefresh: () => {} },
    statusOf(entries),
    api
  );
  // The surface does this from an effect: the prop changes first, then the controller is told.
  const goTo = (next: string) => { folder = next; panel.folderChanged(next); };
  return { panel, api, goTo };
}

describe('git controllers: folder change while a request is in flight', () => {
  it('changes diff: a late success for the old folder is dropped and the new load owns the spinner', async () => {
    const { panel, api, goTo } = setup();
    const old = deferred();
    const fresh = deferred();
    api.stackGitDiff.mockReturnValueOnce(old.promise).mockReturnValueOnce(fresh.promise);
    const entry = file('a.txt');
    void panel.diff.load(entry.path, false, 'modified');
    expect(panel.diff.loading).toBe(true);

    goTo(B);
    expect(panel.diff.loading).toBe(false); // the old folder's drawer is closed with its request
    void panel.diff.load(`${B}\\b.txt`, false, 'modified');
    expect(panel.diff.loading).toBe(true);

    old.resolve(diffOf('+old folder'));
    await flush();
    expect(panel.diff.text).toBe('');
    expect(panel.diff.loading).toBe(true); // not cleared by the stale finally

    fresh.resolve(diffOf('+new folder'));
    await flush();
    expect(panel.diff.text).toBe('+new folder');
    expect(panel.diff.loading).toBe(false);
  });

  it('changes diff: a late failure for the old folder is not shown', async () => {
    const { panel, api, goTo } = setup();
    const old = deferred();
    api.stackGitDiff.mockReturnValueOnce(old.promise);
    void panel.diff.load(file('a.txt').path, false, 'modified');
    goTo(B);
    old.reject(new Error('old folder exploded'));
    await flush();
    expect(panel.diff.text).toBe('');
    expect(panel.diff.loading).toBe(false);
  });

  it('changes diff: a newer load in the same folder wins over an older response', async () => {
    const { panel, api } = setup();
    const first = deferred();
    const second = deferred();
    api.stackGitDiff.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    void panel.diff.load(file('a.txt').path, false, 'modified');
    void panel.diff.load(file('b.txt').path, false, 'modified');
    second.resolve(diffOf('+second'));
    await flush();
    first.resolve(diffOf('+first'));
    await flush();
    expect(panel.diff.text).toBe('+second');
    expect(panel.diff.loading).toBe(false);
  });

  it('history: commit files requested for the old folder are dropped even though the same commit stays selected', async () => {
    const { panel, api, goTo } = setup();
    await panel.history.refresh();
    const old = deferred();
    api.stackGitCommitFiles.mockReturnValueOnce(old.promise);
    panel.history.select('c1');
    expect(panel.history.filesLoading).toBe(true);
    goTo(B);
    old.resolve({ repositoryRoot: A, commitHash: 'c1', files: [{ path: 'late.txt', relativePath: 'late.txt', status: 'M' }] });
    await flush();
    expect(panel.history.files).toEqual([]);
  });

  it('history: a commit-file diff for the old folder is dropped even though the same file stays selected', async () => {
    const { panel, api, goTo } = setup();
    await panel.history.refresh();
    panel.history.select('c1');
    await flush();
    const old = deferred();
    api.stackGitCommitFileDiff.mockReturnValueOnce(old.promise);
    panel.history.selectFile('f.txt');
    expect(panel.diff.loading).toBe(true);
    goTo(B);
    old.resolve({ repositoryRoot: A, commitHash: 'c1', path: 'f.txt', content: '+late' });
    await flush();
    expect(panel.diff.text).not.toContain('+late');
    expect(panel.diff.error).toBe('');
  });

  it('history: a commit-file diff failure for the old folder is not shown', async () => {
    const { panel, api, goTo } = setup();
    await panel.history.refresh();
    panel.history.select('c1');
    await flush();
    const old = deferred();
    api.stackGitCommitFileDiff.mockReturnValueOnce(old.promise);
    panel.history.selectFile('f.txt');
    goTo(B);
    old.reject(new Error('gone'));
    await flush();
    expect(panel.diff.error).toBe('');
  });

  it('stashes: stash files requested for the old folder are dropped', async () => {
    const { panel, api, goTo } = setup();
    api.stackGitStashFiles.mockReturnValueOnce(deferred().promise);
    void panel.stashes.refresh();
    await flush();
    const old = deferred();
    api.stackGitStashFiles.mockReset();
    api.stackGitStashFiles.mockReturnValueOnce(old.promise);
    void panel.stashes.refreshFiles();
    goTo(B);
    old.resolve({ repositoryRoot: A, stashRef: 'stash@{0}', files: [{ path: 'late.txt', relativePath: 'late.txt', status: 'M' }] });
    await flush();
    expect(panel.stashes.files).toEqual([]);
  });

  it('stashes: a stash-file diff for the old folder is dropped', async () => {
    const { panel, api, goTo } = setup();
    await panel.stashes.refresh();
    await flush();
    const old = deferred();
    api.stackGitStashFileDiff.mockReturnValueOnce(old.promise);
    panel.stashes.selectFile('s.txt');
    goTo(B);
    old.resolve({ repositoryRoot: A, stashRef: 'stash@{0}', path: 's.txt', content: '+late stash' });
    await flush();
    expect(panel.diff.text).not.toContain('+late stash');
  });

  it('status: a late status for the old folder does not replace the new folder status', async () => {
    const { panel, api, goTo } = setup();
    const old = deferred();
    api.getStackGitStatus.mockReturnValueOnce(old.promise);
    void panel.status.refresh();
    expect(panel.core.statusLoading).toBe(true);
    goTo(B);
    api.getStackGitStatus.mockResolvedValueOnce({ ...statusOf([file('b.txt')]), repositoryRoot: B });
    await panel.status.refresh();
    old.resolve(statusOf([file('stale.txt')]));
    await flush();
    expect(panel.core.status?.repositoryRoot).toBe(B);
    expect(panel.core.status?.entries.map((entry) => entry.relativePath)).toEqual(['b.txt']);
    expect(panel.core.statusLoading).toBe(false);
  });

  it('row mutation: completion of a mutation started in an earlier visit does not touch the new visit', async () => {
    const { panel, api, goTo } = setup([file('same.txt')]);
    const pending = deferred();
    api.stackGitAddPaths.mockReturnValueOnce(pending.promise);
    panel.status.handleChangeRowAction(file('same.txt'), 'unstaged');
    await flush();
    expect(panel.core.pendingChangeRowPaths.has(file('same.txt').path)).toBe(true);

    goTo(B);
    expect(panel.core.pendingChangeRowPaths.size).toBe(0); // the old visit's pending rows are dropped with the folder
    goTo(A); // A -> B -> A without replacement: still a new visit
    expect(panel.core.pendingChangeRowPaths.size).toBe(0);

    pending.resolve({ repositoryRoot: A, summary: 'late', output: '' });
    await flush();
    expect(panel.core.operationState).not.toBe('success'); // the late completion of the old visit shows nothing
    expect(panel.core.pendingChangeRowPaths.size).toBe(0);
  });
});

describe('git controllers: stash selection', () => {
  it('falls back to the first stash when the selected one vanished, and clears everything when there are none', async () => {
    const { panel, api } = setup();
    await panel.stashes.refresh();
    expect(panel.stashes.selectedRef).toBe('stash@{0}');

    panel.stashes.selectedRef = 'stash@{9}';
    expect(panel.stashes.ensureSelection()).toBe('stash@{0}');

    api.stackGitStashes.mockResolvedValueOnce({ repositoryRoot: A, entries: [] });
    panel.diff.drawerOpen = true;
    await panel.stashes.refresh();
    expect(panel.stashes.selectedRef).toBe('');
    expect(panel.stashes.files).toEqual([]);
    expect(panel.stashes.filesLoading).toBe(false);
    expect(panel.diff.drawerOpen).toBe(false);
  });

  it('drops stash files that arrive after the selection moved to another stash', async () => {
    const { panel, api } = setup();
    api.stackGitStashes.mockResolvedValueOnce({
      repositoryRoot: A,
      entries: [{ ref: 'stash@{0}', index: 0, message: 'one' }, { ref: 'stash@{1}', index: 1, message: 'two' }]
    });
    const slow = deferred();
    api.stackGitStashFiles.mockReturnValueOnce(slow.promise);
    void panel.stashes.refresh();
    await flush();
    api.stackGitStashFiles.mockResolvedValueOnce({ repositoryRoot: A, stashRef: 'stash@{1}', files: [{ path: 'two.txt', relativePath: 'two.txt', status: 'M' }] });
    panel.stashes.select('stash@{1}');
    await flush();
    slow.resolve({ repositoryRoot: A, stashRef: 'stash@{0}', files: [{ path: 'one.txt', relativePath: 'one.txt', status: 'M' }] });
    await flush();
    expect(panel.stashes.files.map((item) => item.path)).toEqual(['two.txt']);
  });
});

describe('git diff rows', () => {
  it('keeps the 4,000-line contract: the hunk header is not a row and the truncation notice is last', async () => {
    const { panel } = setup();
    const big = ['@@ -1,9000 +1,9000 @@', ...Array.from({ length: 8999 }, (_, index) => `+line ${index}`)].join('\n');
    panel.diff.text = big;
    const rows = panel.diff.rows;
    expect(rows).toHaveLength(4000);
    expect(rows.at(-1)?.text).toBe('Diff truncated after 4,000 lines (9,000 total).');
    expect(rows.at(-1)?.kind).toBe('meta');
  });

  it('computes the gutter width with a loop, so a huge row count cannot overflow the call stack', () => {
    const rows = parseStackGitUnifiedDiffRows(['@@ -1,200000 +99990,200000 @@', ...Array.from({ length: 150_000 }, () => '+x')]);
    expect(stackGitDiffGutterWidth(rows)).toBe('6ch');
    expect(stackGitDiffGutterWidth([])).toBe('3ch');
  });
});
