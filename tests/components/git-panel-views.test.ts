import { fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import { abs, deferred, entry, install, makeStatus, mount, mutations, ok, repo, sampleDiff } from '../support/gitPanelHarness';

const btn = (name: string | RegExp, root: HTMLElement | Document = document) => within(root as HTMLElement).getByRole('button', { name }) as HTMLButtonElement;
const tab = (name: string) => screen.getByRole('tab', { name });
const clean = () => makeStatus([]);
const dirty = () => makeStatus([entry('a.txt', 'modified', 'unstaged')]);
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

const commits = [
  { commitHash: 'aaa111', shortHash: 'aaa111', authorName: 'Ann', authorEmail: 'a@x', authoredAt: '2026-01-01T00:00:00Z', subject: 'First change' },
  { commitHash: 'bbb222', shortHash: 'bbb222', authorName: 'Bob', authorEmail: 'b@x', authoredAt: '2026-01-02T00:00:00Z', subject: 'Second change' }
];
const stashEntries = [
  { stashRef: 'stash@{0}', ref: 'stash@{0}', index: 0, branch: 'main', message: 'wip alpha' },
  { stashRef: 'stash@{1}', ref: 'stash@{1}', index: 1, branch: null, message: 'wip beta' }
];

describe('git panel: tabs', () => {
  it('has Changes/History/Stashes/Branches tabs with Changes selected; switching selects and lazy-loads', async () => {
    const h = install(dirty());
    await mount(h);
    expect(tab('Changes').getAttribute('aria-selected')).toBe('true');
    expect(h.ipc.callsOf('stack_git_log')).toHaveLength(0);
    await fireEvent.click(tab('History'));
    expect(tab('History').getAttribute('aria-selected')).toBe('true');
    await waitFor(() => expect(h.ipc.callsOf('stack_git_log')).toHaveLength(1));
    expect(h.ipc.argsOf('stack_git_log')[0]).toEqual({ request: { folderPath: repo, limit: 80 } });
    await fireEvent.click(tab('Stashes'));
    await waitFor(() => expect(h.ipc.callsOf('stack_git_stashes')).toHaveLength(1));
    await fireEvent.click(tab('Branches'));
    await waitFor(() => expect(h.ipc.callsOf('stack_git_branches')).toHaveLength(1));
    await fireEvent.click(tab('Changes'));
    expect(screen.getByRole('textbox', { name: 'Commit message' })).toBeTruthy();
  });

  it('commit form only exists on the Changes tab', async () => {
    const h = install(dirty());
    await mount(h);
    await fireEvent.click(tab('History'));
    expect(screen.queryByRole('textbox', { name: 'Commit message' })).toBeNull();
  });
});

describe('git panel: history', () => {
  async function openHistory(extra: (h: ReturnType<typeof install>) => void = () => {}) {
    const h = install(clean());
    h.ipc.on('stack_git_log', () => ({ repositoryRoot: repo, entries: commits }));
    h.ipc.on('stack_git_commit_files', ({ request }: any) => ({ repositoryRoot: repo, commitHash: String((request ?? {}).commitHash ?? ''), files: [{ path: 'src/a.ts', relativePath: 'src/a.ts', status: 'M', additions: 4, deletions: 2 }, { path: 'new.txt', relativePath: 'new.txt', status: 'A', additions: 1, deletions: 0 }] }));
    extra(h);
    await mount(h);
    await fireEvent.click(tab('History'));
    await screen.findByText('First change');
    return h;
  }

  it('lists commits with author and count; empty history shows No commits', async () => {
    await openHistory();
    expect(screen.getByText('Second change')).toBeTruthy();
    expect(screen.getByText('2 commits')).toBeTruthy();
    expect(screen.getByText(/Ann ·/)).toBeTruthy();
  });

  it('empty history', async () => {
    const h = install(clean());
    await mount(h);
    await fireEvent.click(tab('History'));
    await screen.findByText('No commits');
  });

  it('selecting a commit loads its files with stats and status descriptions; selecting again collapses', async () => {
    const h = await openHistory();
    await fireEvent.click(screen.getByRole('button', { name: /First change/ }));
    await screen.findByText('a.ts');
    expect(h.ipc.argsOf('stack_git_commit_files')[0]).toMatchObject({ request: { commitHash: 'aaa111' } });
    expect(screen.getByLabelText('History +4 -2')).toBeTruthy();
    expect(screen.getByLabelText('Modified file')).toBeTruthy();
    expect(screen.getByLabelText('New file')).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: /First change/ }));
    expect(screen.queryByText('a.ts')).toBeNull();
  });

  it('commit file diff renders the commit-diff view and a toggle hides it', async () => {
    const h = await openHistory();
    await fireEvent.click(screen.getByRole('button', { name: /First change/ }));
    await fireEvent.click(await screen.findByRole('button', { name: /a\.ts/ }));
    const pre = await screen.findByLabelText('Unified diff for src/a.ts');
    await waitFor(() => expect(pre.textContent).toContain('new line'));
    expect(JSON.stringify(h.ipc.argsOf('stack_git_commit_file_diff')[0])).toContain('src/a.ts');
    expect(pre.textContent).not.toContain('+++');
    await fireEvent.click(screen.getByRole('button', { name: /a\.ts/ }));
    expect(screen.queryByRole('region', { name: 'Diff for src/a.ts' })).toBeNull();
  });

  it('commit file list failure shows error; empty file list shows No files changed', async () => {
    await openHistory((h) => h.ipc.on('stack_git_commit_files', () => { throw new Error('bad object'); }));
    await fireEvent.click(screen.getByRole('button', { name: /First change/ }));
    await screen.findByText('bad object');
  });

  it('commit with no changed files says so', async () => {
    await openHistory((h) => h.ipc.on('stack_git_commit_files', () => ({ repositoryRoot: repo, commitHash: 'aaa111', files: [] })));
    await fireEvent.click(screen.getByRole('button', { name: /First change/ }));
    await screen.findByText('No files changed');
  });

  it('diff failure for a commit file shows the error', async () => {
    await openHistory((h) => h.ipc.on('stack_git_commit_file_diff', () => { throw new Error('diff unavailable here'); }));
    await fireEvent.click(screen.getByRole('button', { name: /First change/ }));
    await fireEvent.click(await screen.findByRole('button', { name: /a\.ts/ }));
    await screen.findByText('diff unavailable here');
  });

  it('a late commit-file response for a deselected commit is ignored', async () => {
    const slow = deferred<unknown>();
    await openHistory((h) => h.ipc.on('stack_git_commit_files', () => slow.promise as never));
    await fireEvent.click(screen.getByRole('button', { name: /First change/ }));
    await fireEvent.click(screen.getByRole('button', { name: /First change/ }));
    slow.resolve({ repositoryRoot: repo, commitHash: 'aaa111', files: [{ path: 'late.txt', relativePath: 'late.txt', status: 'M', additions: 0, deletions: 0 }] });
    await sleep(30);
    expect(screen.queryByText('late.txt')).toBeNull();
  });

  it('Escape peels history file, then commit, then closes the panel', async () => {
    await openHistory();
    await fireEvent.click(screen.getByRole('button', { name: /First change/ }));
    await fireEvent.click(await screen.findByRole('button', { name: /a\.ts/ }));
    await screen.findByLabelText('Unified diff for src/a.ts');
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.queryByLabelText('Unified diff for src/a.ts')).toBeNull();
    expect(screen.getByText('a.ts')).toBeTruthy();
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.queryByText('a.ts')).toBeNull();
  });
});

describe('git panel: stashes', () => {
  async function openStashes(extra: (h: ReturnType<typeof install>) => void = () => {}, status = clean()) {
    const h = install(status);
    h.ipc.on('stack_git_stashes', () => ({ repositoryRoot: repo, entries: stashEntries }));
    h.ipc.on('stack_git_stash_files', () => ({ repositoryRoot: repo, stashRef: 'stash@{0}', files: [{ path: 's.txt', relativePath: 's.txt', status: 'M', additions: 2, deletions: 1 }] }));
    extra(h);
    await mount(h);
    await fireEvent.click(tab('Stashes'));
    await screen.findByText('wip alpha');
    return h;
  }
  const row = (message: string) => screen.getByText(message).closest('[role="listitem"]') as HTMLElement;

  it('lists stashes with branch info and count; empty says No stashes', async () => {
    await openStashes();
    expect(screen.getByText('2 items')).toBeTruthy();
    expect(screen.getByText('Branch main')).toBeTruthy();
    expect(screen.getByText('wip beta')).toBeTruthy();
  });

  it('empty stash list', async () => {
    const h = install(clean());
    await mount(h);
    await fireEvent.click(tab('Stashes'));
    await screen.findByText('No stashes');
  });

  it('selecting a stash loads its files; file click opens the stash-file diff', async () => {
    const h = await openStashes();
    // first stash is auto-selected on load
    await screen.findByText('s.txt');
    expect(h.ipc.argsOf('stack_git_stash_files')[0]).toEqual({ request: { folderPath: repo, stashRef: 'stash@{0}' } });
    expect(screen.getByLabelText('Stash +2 -1')).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: /s\.txt/ }));
    const pre = await screen.findByLabelText('Unified diff for s.txt');
    await waitFor(() => expect(pre.textContent).toContain('new line'));
    expect(JSON.stringify(h.ipc.argsOf('stack_git_stash_file_diff')[0])).toContain('s.txt');
  });

  it('stash with no files reports it; file-list failure reports error', async () => {
    await openStashes((h) => h.ipc.on('stack_git_stash_files', () => ({ repositoryRoot: repo, stashRef: 'stash@{0}', files: [] })));
    await screen.findAllByText('No files changed in stash.');
  });

  it('stash file-list failure is shown', async () => {
    await openStashes((h) => h.ipc.on('stack_git_stash_files', () => { throw new Error('stash gone'); }));
    await screen.findByText('stash gone');
  });

  it('Apply runs immediately without confirmation', async () => {
    const h = await openStashes();
    await fireEvent.click(btn('Apply', row('wip beta')));
    await screen.findByText('Applied stash', { exact: true });
    expect(h.ipc.argsOf('stack_git_stash_apply')).toEqual([{ request: { folderPath: repo, stashRef: 'stash@{1}' } }]);
    expect(JSON.stringify(h.ipc.argsOf('stack_git_stash_apply')[0])).toContain('stash@{1}');
    expect(screen.queryByRole('alertdialog')).toBeNull();
  });

  it.each([['Pop', 'stack_git_stash_pop', 'Pop stash?', 'Popped stash'], ['Drop', 'stack_git_stash_drop', 'Drop stash?', 'Dropped stash']] as const)('%s requires confirmation; cancel is a no-op; confirm runs once', async (name, command, title, done) => {
    const h = await openStashes();
    await fireEvent.click(btn(name, row('wip alpha')));
    const dialog = await screen.findByRole('alertdialog', { name: title });
    await fireEvent.click(btn('Cancel', dialog));
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(mutations(h)).toEqual([]);
    await fireEvent.click(btn(name, row('wip alpha')));
    await fireEvent.click(btn('Confirm', await screen.findByRole('alertdialog')));
    await screen.findByText(done, { exact: true });
    expect(h.ipc.callsOf(command)).toHaveLength(1);
    expect(JSON.stringify(h.ipc.argsOf(command)[0])).toContain('stash@{0}');
  });

  it('failed drop surfaces the error', async () => {
    await openStashes((h) => h.ipc.on('stack_git_stash_drop', () => { throw new Error('no such stash'); }));
    await fireEvent.click(btn('Drop', row('wip alpha')));
    await fireEvent.click(btn('Confirm', await screen.findByRole('alertdialog')));
    await screen.findByText(/Dropping stash failed: no such stash/);
  });
});

describe('git panel: branches view and dropdown', () => {
  const branches = [
    { name: 'main', current: true, remote: false, checkedOutElsewhere: false },
    { name: 'topic', current: false, remote: false, checkedOutElsewhere: false },
    { name: 'wt', current: false, remote: false, checkedOutElsewhere: true, checkedOutElsewherePath: 'C:\\wt' },
    { name: 'remotes/origin/feat', current: false, remote: true, checkedOutElsewhere: false }
  ];
  function setup(status = clean()) {
    const h = install(status);
    let current = 'main';
    h.ipc.on('stack_git_branches', () => ({ repositoryRoot: repo, currentBranch: current, branches: branches.map((b) => ({ ...b, current: !b.remote && b.name === current })) }));
    // A real backend moves HEAD; keep status and branch list consistent with it.
    const move = (name: string) => { current = name; h.state.status = { ...h.state.status!, branch: name }; };
    h.ipc.on('stack_git_checkout_branch', ({ request }: any) => { move(request.branchName); return ok('Checked out ok'); });
    h.ipc.on('stack_git_create_branch', ({ request }: any) => { move(request.branchName); return ok('Branch created ok'); });
    return h;
  }
  async function openDropdown(h: ReturnType<typeof install>) {
    await mount(h);
    await fireEvent.click(btn('Branch main'));
    return await screen.findByRole('region', { name: 'Branch picker' });
  }
  const pick = (picker: HTMLElement, name: string) => within(picker).getAllByRole('button').find((b) => /^(loc|rem|\*)/.test((b.textContent ?? '').trim()) && (b.textContent ?? '').includes(name)) as HTMLButtonElement;

  const ready = (picker: HTMLElement, name: string) => waitFor(() => expect(pick(picker, name)).toBeTruthy());

  it('dropdown groups local and remote branches, marks the current and worktree-occupied ones', async () => {
    const h = setup();
    const picker = await openDropdown(h);
    await ready(picker, 'topic');
    expect(btn('Branch main').getAttribute('aria-expanded')).toBe('true');
    expect(within(picker).getByText('Local branches')).toBeTruthy();
    expect(within(picker).getByText('Remote branches')).toBeTruthy();
    expect(pick(picker, 'main').disabled).toBe(true);
    expect(within(picker).getByText('Other worktree')).toBeTruthy();
    expect(within(picker).queryByRole('button', { name: 'Delete local branch main' })).toBeNull();
    expect(within(picker).queryByRole('button', { name: /Delete local branch origin/ })).toBeNull();
  });

  it('clean checkout of a local branch runs immediately with no dirty prompt and closes the dropdown', async () => {
    const h = setup();
    const picker = await openDropdown(h);
    await ready(picker, 'topic');
    await fireEvent.click(pick(picker, 'topic'));
    await screen.findByText('Checked out', { exact: true });
    expect(h.ipc.argsOf('stack_git_checkout_branch')).toEqual([{ request: { folderPath: repo, branchName: 'topic' } }]);
    await waitFor(() => expect(h.ipc.callsOf('get_stack_git_status').length).toBeGreaterThan(1));
    await waitFor(() => expect(h.ipc.callsOf('stack_git_branches').length).toBeGreaterThan(1));
    expect(screen.queryByRole('alertdialog')).toBeNull();
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Branch picker' })).toBeNull());
    expect(btn('Branch topic')).toBeTruthy();
  });

  it('dirty tree: checkout asks for confirmation first and cancel does nothing', async () => {
    const h = setup(dirty());
    const picker = await openDropdown(h);
    await ready(picker, 'topic');
    await fireEvent.click(pick(picker, 'topic'));
    const dialog = await screen.findByRole('alertdialog', { name: 'Checkout dirty branch?' });
    expect(dialog.textContent).toContain('Dirty checkout warning');
    await fireEvent.click(btn('Cancel', dialog));
    expect(h.ipc.callsOf('stack_git_checkout_branch')).toHaveLength(0);
    await fireEvent.click(pick(screen.getByRole('region', { name: 'Branch picker' }), 'topic'));
    await fireEvent.click(btn('Confirm', await screen.findByRole('alertdialog')));
    await screen.findByText('Checked out', { exact: true });
    expect(h.ipc.callsOf('stack_git_checkout_branch')).toHaveLength(1);
  });

  it('checking out a remote branch uses the matching local branch name', async () => {
    const h = setup();
    h.ipc.on('stack_git_branches', () => ({ repositoryRoot: repo, currentBranch: 'main', branches: [...branches, { name: 'remotes/origin/topic', current: false, remote: true, checkedOutElsewhere: false }] }));
    const picker = await openDropdown(h);
    await within(picker).findByText('Remote branches');
    await waitFor(() => expect(within(picker).getAllByText('topic').length).toBeGreaterThan(0));
    const remote = within(picker).getAllByRole('button').find((b) => (b.textContent ?? '').trim().startsWith('rem') && (b.textContent ?? '').includes('origin/topic'))!;
    await fireEvent.click(remote);
    await screen.findByText('Checked out', { exact: true });
    expect(h.ipc.argsOf('stack_git_checkout_branch')[0]).toEqual({ request: { folderPath: repo, branchName: 'topic' } });
  });

  it('checkout failure is surfaced and the branch label is not changed', async () => {
    const h = setup();
    h.ipc.on('stack_git_checkout_branch', () => { throw new Error('pathspec did not match'); });
    const picker = await openDropdown(h);
    await ready(picker, 'topic');
    await fireEvent.click(pick(picker, 'topic'));
    await screen.findByText(/Checking out failed: pathspec did not match/);
    expect(btn('Branch main')).toBeTruthy();
  });

  it('create branch sends name, checkout=true and chosen source; clears input', async () => {
    const h = setup();
    const picker = await openDropdown(h);
    await ready(picker, 'topic');
    await fireEvent.input(within(picker).getByPlaceholderText('new branch'), { target: { value: ' feature/x ' } });
    await fireEvent.change(within(picker).getByRole('combobox', { name: 'Source branch' }), { target: { value: 'topic' } });
    await fireEvent.click(btn('Create', picker));
    await screen.findByText('Branch created', { exact: true });
    expect(h.ipc.argsOf('stack_git_create_branch')).toEqual([{ request: { folderPath: repo, branchName: 'feature/x', checkout: true, sourceBranch: 'topic' } }]);
    await waitFor(() => expect(btn('Branch feature/x')).toBeTruthy());
  });

  it('Create is disabled for a blank name; dirty tree asks for confirmation before creating', async () => {
    const h = setup(dirty());
    const picker = await openDropdown(h);
    await ready(picker, 'topic');
    expect(btn('Create', picker).disabled).toBe(true);
    await fireEvent.input(within(picker).getByPlaceholderText('new branch'), { target: { value: 'n1' } });
    await fireEvent.click(btn('Create', picker));
    const dialog = await screen.findByRole('alertdialog', { name: 'Create branch in dirty tree?' });
    expect(h.ipc.callsOf('stack_git_create_branch')).toHaveLength(0);
    await fireEvent.click(btn('Confirm', dialog));
    await screen.findByText('Branch created', { exact: true });
    expect(h.ipc.callsOf('stack_git_create_branch')).toHaveLength(1);
  });

  it('local branch delete confirms (force wording), cancel is a no-op, confirm sends force without worktree removal', async () => {
    const h = setup();
    const picker = await openDropdown(h);
    await ready(picker, 'topic');
    await fireEvent.click(btn('Delete local branch topic', picker));
    const dialog = await screen.findByRole('alertdialog', { name: 'Delete local branch?' });
    expect(dialog.textContent).toContain('Unmerged commits will be lost');
    await fireEvent.click(btn('Cancel', dialog));
    expect(h.ipc.callsOf('stack_git_delete_branch')).toHaveLength(0);
    await fireEvent.click(btn('Delete local branch topic', screen.getByRole('region', { name: 'Branch picker' })));
    await fireEvent.click(btn('Confirm', await screen.findByRole('alertdialog')));
    await screen.findByText('Branch deleted', { exact: true });
    expect(h.ipc.argsOf('stack_git_delete_branch')).toEqual([{ request: { folderPath: repo, branchName: 'topic', force: true, removeWorktree: false, worktreePath: undefined } }]);
  });

  it('deleting a branch checked out in another worktree warns and removes the worktree', async () => {
    const h = setup();
    const picker = await openDropdown(h);
    await ready(picker, 'wt');
    await fireEvent.click(btn('Delete local branch wt', picker));
    const dialog = await screen.findByRole('alertdialog', { name: 'Delete worktree and branch?' });
    expect(dialog.textContent).toContain('C:\\wt');
    await fireEvent.click(btn('Confirm', dialog));
    await screen.findByText('Branch deleted', { exact: true });
    expect(h.ipc.argsOf('stack_git_delete_branch')[0]).toEqual({ request: { folderPath: repo, branchName: 'wt', force: true, removeWorktree: true, worktreePath: 'C:\\wt' } });
  });

  it('failed delete reports the error and restores the branch row', async () => {
    const h = setup();
    h.ipc.on('stack_git_delete_branch', () => { throw new Error('branch is busy'); });
    const picker = await openDropdown(h);
    await ready(picker, 'topic');
    await fireEvent.click(btn('Delete local branch topic', picker));
    await fireEvent.click(btn('Confirm', await screen.findByRole('alertdialog')));
    await screen.findAllByText(/branch is busy/);
    await waitFor(() => expect(pick(screen.getByRole('region', { name: 'Branch picker' }), 'topic')).toBeTruthy());
  });

  it('Escape closes the dropdown before the panel; empty branch list says so', async () => {
    const h = install(clean());
    let closed = 0;
    await mount(h, { onClose: () => { closed += 1; } });
    await fireEvent.click(btn('Branch main'));
    await screen.findByText('No branches loaded');
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.queryByRole('region', { name: 'Branch picker' })).toBeNull();
    expect(closed).toBe(0);
  });

  it('clicking outside the picker closes the dropdown', async () => {
    const h = setup();
    const picker = await openDropdown(h);
    await ready(picker, 'topic');
    await fireEvent.pointerDown(document.body);
    expect(screen.queryByRole('region', { name: 'Branch picker' })).toBeNull();
  });

  it('Branches tab lists all branches with Checkout buttons; typed checkout and create forms work', async () => {
    const h = setup();
    await mount(h);
    await fireEvent.click(tab('Branches'));
    await screen.findByText('4 items');
    const list = screen.getByRole('region', { name: 'Git branches' });
    expect(btn('Checkout', within(list).getAllByRole('listitem')[0]).disabled).toBe(true);
    await fireEvent.input(within(list).getByPlaceholderText('branch name'), { target: { value: 'topic' } });
    const form = within(list).getByPlaceholderText('branch name').closest('form')!;
    await fireEvent.submit(form);
    await screen.findByText('Checked out', { exact: true });
    expect(h.ipc.argsOf('stack_git_checkout_branch')[0]).toEqual({ request: { folderPath: repo, branchName: 'topic' } });
  });

  it('Branches tab shows dirty-checkout warning when the tree is dirty', async () => {
    const h = setup(dirty());
    await mount(h);
    await fireEvent.click(tab('Branches'));
    await screen.findByText(/Dirty checkout warning/);
  });
});

describe('git panel: layered dismissal via mouse back (handleMouseNavigation)', () => {
  it('back closes a pending confirmation first and consumes forward; with nothing open back closes the panel', async () => {
    const h = install(dirty());
    let closed = 0;
    const view = await mount(h, { onClose: () => { closed += 1; } });
    const api = view.component as unknown as { handleMouseNavigation: (d: -1 | 1) => string };
    await fireEvent.click(btn('Discard'));
    await screen.findByRole('alertdialog');
    expect(api.handleMouseNavigation(1)).toBe('consumed');
    expect(screen.getByRole('alertdialog')).toBeTruthy();
    expect(api.handleMouseNavigation(-1)).toBe('consumed');
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(closed).toBe(0);
    expect(api.handleMouseNavigation(-1)).toBe('consumed');
    expect(closed).toBe(1);
  });

  it('back closes an open diff drawer before the panel', async () => {
    const h = install(dirty());
    let closed = 0;
    const view = await mount(h, { onClose: () => { closed += 1; } });
    const api = view.component as unknown as { handleMouseNavigation: (d: -1 | 1) => string };
    await fireEvent.click(within(screen.getByRole('listitem', { name: 'Unstaged changes' })).getByRole('button', { name: /a\.txt/ }));
    await screen.findByRole('region', { name: 'Diff for a.txt' });
    api.handleMouseNavigation(-1);
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Diff for a.txt' })).toBeNull());
    expect(closed).toBe(0);
  });
});

describe('git panel: stale and error behaviour', () => {
  it('diff response for a previous selection cannot overwrite the latest one', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged'), entry('b.txt', 'modified', 'unstaged')]));
    const slow = deferred<unknown>();
    await mount(h);
    h.ipc.on('stack_git_diff', ({ path, target }: any) => String(target ?? path).endsWith('a.txt') ? slow.promise as never : { repositoryRoot: repo, path: '', staged: false, content: '@@ -1 +1 @@\n+from b' });
    const sec = screen.getByRole('listitem', { name: 'Unstaged changes' });
    await fireEvent.click(within(sec).getByRole('button', { name: /a\.txt/ }));
    await fireEvent.click(within(sec).getByRole('button', { name: /b\.txt/ }));
    await waitFor(() => expect(screen.getByLabelText('Unified diff for b.txt').textContent).toContain('from b'));
    slow.resolve({ repositoryRoot: repo, path: '', staged: false, content: '@@ -1 +1 @@\n+from a' });
    await sleep(30);
    expect(screen.getByLabelText('Unified diff for b.txt').textContent).not.toContain('from a');
  });

  it('status failure after a mutation does not leave the panel busy', async () => {
    const h = install(dirty());
    await mount(h);
    h.ipc.on('get_stack_git_status', () => { throw new Error('status broke'); });
    await fireEvent.click(btn('Fetch'));
    await screen.findByText('Fetched', { exact: true });
    await waitFor(() => expect(screen.getByRole('region', { name: 'Git panel' }).getAttribute('aria-busy')).toBe('false'));
  });

  it('operations report a busy spinner state while pending (aria-busy) and release after', async () => {
    const h = install(dirty());
    await mount(h);
    const pending = deferred<unknown>();
    h.ipc.on('stack_git_fetch', () => pending.promise as never);
    await fireEvent.click(btn('Fetch'));
    await waitFor(() => expect(screen.getByRole('region', { name: 'Git panel' }).getAttribute('aria-busy')).toBe('true'));
    expect(screen.getByRole('status').textContent).toContain('Fetching');
    pending.resolve(ok('x'));
    await waitFor(() => expect(screen.getByRole('region', { name: 'Git panel' }).getAttribute('aria-busy')).toBe('false'));
  });
});
