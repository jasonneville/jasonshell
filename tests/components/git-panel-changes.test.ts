import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import StackGitPanel from '../../src/components/StackGitPanel.svelte';
import { abs, deferred, entry, install, makeStatus, mount, mutations, ok, repo } from '../support/gitPanelHarness';

const btn = (name: string | RegExp) => screen.getByRole('button', { name }) as HTMLButtonElement;
const section = (label: 'Staged' | 'Unstaged') => screen.getByRole('listitem', { name: `${label} changes` });
const rowButton = (label: 'Staged' | 'Unstaged', file: RegExp) => within(section(label)).getByRole('button', { name: file });
const rowShell = (label: 'Staged' | 'Unstaged', name: string) => within(section(label)).getByText(name).closest('[role="listitem"]') as HTMLElement;
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

describe('git panel: load, sections, counts', () => {
  it('requests status for the folder and groups entries into staged/unstaged sections with counts', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'staged'), entry('b.txt', 'modified', 'unstaged'), entry('c.txt', 'added', 'both')]));
    await mount(h);
    expect(h.ipc.argsOf('get_stack_git_status')[0]).toEqual({ path: repo });
    expect(within(section('Staged')).getByRole('button', { name: /^Staged \(2 files\)/ })).toBeTruthy();
    expect(within(section('Unstaged')).getByRole('button', { name: /^Unstaged \(2 files\)/ })).toBeTruthy();
    expect(within(section('Staged')).getByText('a.txt')).toBeTruthy();
    expect(within(section('Staged')).getByText('c.txt')).toBeTruthy();
    expect(within(section('Unstaged')).getByText('c.txt')).toBeTruthy();
  });

  it('shows singular file count, per-row line counts and status labels', async () => {
    const h = install(makeStatus([entry('a.txt', 'deleted', 'unstaged', { unstagedAdditions: 3, unstagedDeletions: 7 })]));
    await mount(h);
    expect(within(section('Unstaged')).getByRole('button', { name: /\(1 file\)/ })).toBeTruthy();
    expect(within(section('Unstaged')).getByLabelText('Changes +3 -7')).toBeTruthy();
    expect(within(section('Unstaged')).getByLabelText('Deleted')).toBeTruthy();
    expect(screen.queryByRole('listitem', { name: 'Staged changes' })).toBeNull();
  });

  it('splits nested relative paths into directory and name', async () => {
    const h = install(makeStatus([entry('src/lib/a.ts', 'modified', 'unstaged')]));
    await mount(h);
    expect(within(section('Unstaged')).getByText('a.ts')).toBeTruthy();
    expect(within(section('Unstaged')).getByText('src/lib')).toBeTruthy();
  });

  it('empty clean tree shows empty state and disables stash/commit', async () => {
    const h = install(makeStatus([]));
    await mount(h);
    expect(screen.getByText('No changes, working tree clean')).toBeTruthy();
    expect(btn('Stash').disabled).toBe(true);
    expect(btn('Commit').disabled).toBe(true);
  });

  it('no repository (null status) disables sync actions', async () => {
    const h = install(null);
    await mount(h);
    expect(btn('Fetch').disabled).toBe(true);
    expect(btn('Pull').disabled).toBe(true);
    expect(btn('Push').disabled).toBe(true);
  });

  it('status load failure leaves the panel usable but with sync disabled', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged')]));
    h.ipc.on('get_stack_git_status', () => { throw new Error('git missing'); });
    render(StackGitPanel, { folderPath: repo, initialStatus: null });
    await screen.findByRole('region', { name: 'Git panel' });
    await waitFor(() => expect(h.ipc.callsOf('get_stack_git_status')).toHaveLength(1));
    expect(btn('Fetch').disabled).toBe(true);
  });

  it('upstream pill shows ahead/behind counts or Synced', async () => {
    const h = install(makeStatus([], { ahead: 2, behind: 1 }));
    await mount(h);
    expect(screen.getByLabelText('Upstream status').textContent).toMatch(/↑2\s*↓1/);
  });

  it('upstream pill says Synced when counts are zero', async () => {
    const h = install(makeStatus([], { ahead: 0, behind: 0 }));
    await mount(h);
    expect(screen.getByLabelText('Upstream status').textContent).toContain('Synced');
  });

  it('refresh button reloads status and notifies the parent', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged')]));
    let refreshed = 0;
    await mount(h, { onRefresh: () => { refreshed += 1; } });
    const before = h.ipc.callsOf('get_stack_git_status').length;
    await fireEvent.click(btn('Refresh git panel'));
    await waitFor(() => expect(h.ipc.callsOf('get_stack_git_status').length).toBe(before + 1));
    expect(refreshed).toBe(1);
  });

  it('close button and Escape call onClose', async () => {
    const h = install(makeStatus([]));
    let closed = 0;
    await mount(h, { onClose: () => { closed += 1; } });
    await fireEvent.click(btn('Close git panel'));
    expect(closed).toBe(1);
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(closed).toBe(2);
  });

  it('collapsing a group hides its rows; expanding restores them', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged')]));
    await mount(h);
    const toggle = within(section('Unstaged')).getByRole('button', { name: /^Unstaged \(/ });
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    await fireEvent.click(toggle);
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    expect(screen.queryByText('a.txt')).toBeNull();
    await fireEvent.click(toggle);
    expect(screen.getByText('a.txt')).toBeTruthy();
  });

  it('late status for an old folder is discarded after the folder changes', async () => {
    const h = install(null);
    const slow = deferred<unknown>();
    h.ipc.on('get_stack_git_status', ({ path }) => path === repo
      ? slow.promise as never
      : makeStatus([entry('new.txt', 'modified', 'unstaged')], { repositoryRoot: 'C:\\other' }));
    const view = render(StackGitPanel, { folderPath: repo, initialStatus: null });
    await waitFor(() => expect(h.ipc.callsOf('get_stack_git_status')).toHaveLength(1));
    await view.rerender({ folderPath: 'C:\\other' });
    await screen.findByText('new.txt');
    slow.resolve(makeStatus([entry('old.txt', 'modified', 'unstaged')]));
    await sleep(30);
    expect(screen.queryByText('old.txt')).toBeNull();
    expect(screen.getByText('new.txt')).toBeTruthy();
  });
});

describe('git panel: stage / unstage / discard', () => {
  it('stage row sends the single path, then refreshes and moves the row', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged'), entry('b.txt', 'modified', 'unstaged')]));
    await mount(h);
    h.ipc.on('stack_git_add_paths', () => {
      h.state.status = makeStatus([entry('a.txt', 'modified', 'staged'), entry('b.txt', 'modified', 'unstaged')]);
      return ok('Staged a');
    });
    await fireEvent.click(within(rowShell('Unstaged', 'a.txt')).getByRole('button', { name: 'Stage' }));
    await screen.findByText('Staged', { exact: true });
    expect(h.ipc.argsOf('stack_git_add_paths')).toEqual([{ request: { folderPath: repo, paths: [abs('a.txt')] } }]);
    await waitFor(() => expect(within(section('Staged')).getByText('a.txt')).toBeTruthy());
    expect(within(section('Unstaged')).queryByText('a.txt')).toBeNull();
  });

  it('stage all sends every unstaged path in order', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged'), entry('b.txt', 'untracked', 'unstaged')]));
    await mount(h);
    await fireEvent.click(btn('Stage all unstaged files'));
    await screen.findByText('Staged', { exact: true });
    expect(h.ipc.argsOf('stack_git_add_paths')).toEqual([{ request: { folderPath: repo, paths: [abs('a.txt'), abs('b.txt')] } }]);
  });

  it('unstage row and unstage all send paths to the unstage command', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'staged'), entry('b.txt', 'added', 'staged')]));
    await mount(h);
    await fireEvent.click(within(rowShell('Staged', 'a.txt')).getByRole('button', { name: 'Unstage' }));
    await screen.findByText('Unstaged', { exact: true });
    await waitFor(() => expect(btn('Unstage all staged files').disabled).toBe(false));
    expect(h.ipc.argsOf('stack_git_unstage_paths')[0]).toEqual({ request: { folderPath: repo, paths: [abs('a.txt')] } });
    h.state.status = makeStatus([entry('a.txt', 'modified', 'staged'), entry('b.txt', 'added', 'staged')]);
    await fireEvent.click(btn('Refresh git panel'));
    await waitFor(() => expect(within(section('Staged')).getByText('a.txt')).toBeTruthy());
    await fireEvent.click(btn('Unstage all staged files'));
    await waitFor(() => expect(h.ipc.callsOf('stack_git_unstage_paths')).toHaveLength(2));
    expect(h.ipc.argsOf('stack_git_unstage_paths')[1]).toEqual({ request: { folderPath: repo, paths: [abs('a.txt'), abs('b.txt')] } });
  });

  it('failed stage rolls the row back to unstaged and shows the error', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged')]));
    await mount(h);
    h.ipc.on('stack_git_add_paths', () => { throw new Error('index locked'); });
    await fireEvent.click(within(section('Unstaged')).getByRole('button', { name: 'Stage' }));
    await screen.findByText(/Staging failed: index locked/);
    expect(within(section('Unstaged')).getByText('a.txt')).toBeTruthy();
    expect(screen.queryByRole('listitem', { name: 'Staged changes' })).toBeNull();
    expect(screen.getByRole('alert')).toBeTruthy();
  });

  it('row stage moves optimistically before the backend responds and blocks conflicting actions', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged'), entry('b.txt', 'modified', 'unstaged')]));
    await mount(h);
    const pending = deferred<unknown>();
    h.ipc.on('stack_git_add_paths', () => pending.promise as never);
    await fireEvent.click(within(rowShell('Unstaged', 'a.txt')).getByRole('button', { name: 'Stage' }));
    await waitFor(() => expect(within(section('Staged')).getByText('a.txt')).toBeTruthy());
    expect(btn('Fetch').disabled).toBe(true);
    expect(btn('Stage all unstaged files').disabled).toBe(true);
    pending.resolve(ok('done'));
    await waitFor(() => expect(btn('Fetch').disabled).toBe(false));
  });

  it('discard asks for confirmation; cancel sends nothing; confirm reverts exactly that path', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged')]));
    await mount(h);
    await fireEvent.click(btn('Discard'));
    const dialog = await screen.findByRole('alertdialog', { name: 'Discard selected file?' });
    expect(within(dialog).getByText(/cannot be undone/)).toBeTruthy();
    await fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(mutations(h)).toEqual([]);
    await fireEvent.click(btn('Discard'));
    await fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Confirm' }));
    await screen.findByText('Discarded', { exact: true });
    expect(h.ipc.argsOf('stack_git_revert_paths')).toEqual([{ request: { folderPath: repo, paths: [abs('a.txt')] } }]);
  });

  it('untracked and staged-only rows offer no discard action', async () => {
    const h = install(makeStatus([entry('n.txt', 'untracked', 'unstaged'), entry('s.txt', 'modified', 'staged')]));
    await mount(h);
    expect(screen.queryByRole('button', { name: 'Discard' })).toBeNull();
  });

  it('failed discard shows the error and keeps the row', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged')]));
    h.ipc.on('stack_git_revert_paths', () => { throw new Error('locked file'); });
    await mount(h);
    await fireEvent.click(btn('Discard'));
    await fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Confirm' }));
    await screen.findByText(/Discarding failed: locked file/);
    expect(screen.getByText('a.txt')).toBeTruthy();
  });

  it('Space on a focused row stages it; Enter opens its diff', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged')]));
    await mount(h);
    h.ipc.on('stack_git_add_paths', () => { h.state.status = makeStatus([entry('a.txt', 'modified', 'staged')]); return ok('s'); });
    await fireEvent.keyDown(rowButton('Unstaged', /a\.txt/), { key: ' ' });
    await waitFor(() => expect(h.ipc.callsOf('stack_git_add_paths')).toHaveLength(1));
    await screen.findByText('Staged', { exact: true });
    await waitFor(() => expect(btn('Fetch').disabled).toBe(false));
    await fireEvent.keyDown(rowButton('Staged', /a\.txt/), { key: 'Enter' });
    await screen.findByRole('region', { name: 'Diff for a.txt' });
  });
});

describe('git panel: diff rendering', () => {
  it.each([['Unstaged', false], ['Staged', true]] as const)('%s row opens a drawer that requests the matching diff side and hides patch headers', async (label, staged) => {
    const h = install(makeStatus([entry('a.txt', 'modified', staged ? 'staged' : 'unstaged')]));
    await mount(h);
    await fireEvent.click(rowButton(label, /a\.txt/));
    const pre = await screen.findByLabelText('Unified diff for a.txt');
    await waitFor(() => expect(pre.textContent).toContain('new line'));
    const args = JSON.stringify(h.ipc.argsOf('stack_git_diff')[0]);
    expect(args).toContain(abs('a.txt').replaceAll('\\', '\\\\'));
    expect(args).toContain(`${staged}`);
    expect(pre.textContent).toContain('old line');
    expect(pre.textContent).toContain('ctx line');
    expect(pre.textContent).not.toContain('index 111');
    expect(pre.textContent).not.toContain('+++');
  });

  it('clicking the open row again closes the drawer', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged')]));
    await mount(h);
    await fireEvent.click(rowButton('Unstaged', /a\.txt/));
    await screen.findByRole('region', { name: 'Diff for a.txt' });
    await fireEvent.click(rowButton('Unstaged', /a\.txt/));
    expect(screen.queryByRole('region', { name: 'Diff for a.txt' })).toBeNull();
  });

  it('Escape closes the diff drawer first, then the panel', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged')]));
    let closed = 0;
    await mount(h, { onClose: () => { closed += 1; } });
    await fireEvent.click(rowButton('Unstaged', /a\.txt/));
    await screen.findByRole('region', { name: 'Diff for a.txt' });
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.queryByRole('region', { name: 'Diff for a.txt' })).toBeNull();
    expect(closed).toBe(0);
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(closed).toBe(1);
  });

  it('untracked unstaged file shows preview-unavailable without a diff request', async () => {
    const h = install(makeStatus([entry('n.txt', 'untracked', 'unstaged')]));
    await mount(h);
    await fireEvent.click(rowButton('Unstaged', /n\.txt/));
    expect((await screen.findByLabelText('Unified diff for n.txt')).textContent).toContain('Preview unavailable until staged.');
    expect(h.ipc.callsOf('stack_git_diff')).toHaveLength(0);
  });

  it('empty diff content shows a placeholder', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged')]));
    h.ipc.on('stack_git_diff', () => ({ repositoryRoot: repo, path: '', staged: false, content: '' }));
    await mount(h);
    await fireEvent.click(rowButton('Unstaged', /a\.txt/));
    await waitFor(() => expect(screen.getByLabelText('Unified diff for a.txt').textContent).toContain('No diff content.'));
  });

  it('backend diff failure shows the error text', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged')]));
    h.ipc.on('stack_git_diff', () => { throw new Error('diff exploded'); });
    await mount(h);
    await fireEvent.click(rowButton('Unstaged', /a\.txt/));
    await waitFor(() => expect(screen.getByLabelText('Unified diff for a.txt').textContent).toContain('diff exploded'));
  });

  it('binary notice is visible', async () => {
    const h = install(makeStatus([entry('a.bin', 'modified', 'unstaged')]));
    h.ipc.on('stack_git_diff', () => ({ repositoryRoot: repo, path: '', staged: false, content: 'diff --git a/a.bin b/a.bin\nBinary files a/a.bin and b/a.bin differ' }));
    await mount(h);
    await fireEvent.click(rowButton('Unstaged', /a\.bin/));
    await waitFor(() => expect(screen.getByLabelText('Unified diff for a.bin').textContent).toContain('Binary files a/a.bin and b/a.bin differ'));
  });

  it('oversized diff is truncated with a total-lines notice', async () => {
    const h = install(makeStatus([entry('big.txt', 'modified', 'unstaged')]));
    const big = ['@@ -1,5000 +1,5000 @@', ...Array.from({ length: 5000 }, (_, i) => `+line ${i}`)].join('\n');
    h.ipc.on('stack_git_diff', () => ({ repositoryRoot: repo, path: '', staged: false, content: big }));
    await mount(h);
    await fireEvent.click(rowButton('Unstaged', /big\.txt/));
    const pre = await screen.findByLabelText('Unified diff for big.txt');
    await waitFor(() => expect(pre.textContent).toMatch(/Diff truncated after 4.000 lines \(5.001 total\)/));
    expect(pre.textContent).not.toContain('line 4500');
  });

  it('refreshing while a drawer is open reloads its diff; if the row vanished the drawer closes', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged')]));
    await mount(h);
    await fireEvent.click(rowButton('Unstaged', /a\.txt/));
    await screen.findByRole('region', { name: 'Diff for a.txt' });
    await fireEvent.click(btn('Refresh git panel'));
    await waitFor(() => expect(h.ipc.callsOf('stack_git_diff')).toHaveLength(2));
    h.state.status = makeStatus([entry('b.txt', 'modified', 'unstaged')]);
    await fireEvent.click(btn('Refresh git panel'));
    await screen.findByText('b.txt');
    expect(screen.queryByRole('region', { name: /Diff for/ })).toBeNull();
  });
});

describe('git panel: commit, push, sync', () => {
  const staged = () => makeStatus([entry('a.txt', 'modified', 'staged'), entry('b.txt', 'modified', 'unstaged')]);
  const message = () => screen.getByRole('textbox', { name: 'Commit message' }) as HTMLTextAreaElement;
  const type = (value: string) => fireEvent.input(message(), { target: { value } });

  it('commit requires staged files and a non-blank message; sends only staged paths and trims message', async () => {
    const h = install(staged());
    await mount(h);
    expect(btn('Commit').disabled).toBe(true);
    await type('   ');
    expect(btn('Commit').disabled).toBe(true);
    await type('  fix thing  ');
    expect(btn('Commit').disabled).toBe(false);
    await fireEvent.click(btn('Commit'));
    await screen.findByText('Committed', { exact: true });
    expect(h.ipc.argsOf('stack_git_commit')).toEqual([{ request: { folderPath: repo, message: 'fix thing', paths: [abs('a.txt')] } }]);
    expect(message().value).toBe('');
    expect(mutations(h)).toEqual(['stack_git_commit']);
  });

  it('commit is disabled with nothing staged', async () => {
    const h = install(makeStatus([entry('b.txt', 'modified', 'unstaged')]));
    await mount(h);
    await type('msg');
    expect(btn('Commit').disabled).toBe(true);
    expect(btn('Commit & Push').disabled).toBe(true);
  });

  it('commit is disabled while conflicts exist', async () => {
    const h = install(makeStatus([entry('a.txt', 'conflict', 'both')], { conflicts: 1 }));
    await mount(h);
    await type('msg');
    expect(btn('Commit').disabled).toBe(true);
    expect(btn('Commit & Push').disabled).toBe(true);
  });

  it('commit failure keeps the message and shows the error; no push attempted', async () => {
    const h = install(staged());
    h.ipc.on('stack_git_commit', () => { throw new Error('hook rejected'); });
    await mount(h);
    await type('msg');
    await fireEvent.click(btn('Commit & Push'));
    await screen.findByText(/Committing failed: hook rejected/);
    expect(message().value).toBe('msg');
    expect(mutations(h)).toEqual(['stack_git_commit']);
  });

  it('Commit & Push: push failure keeps the commit, notifies parent and retry via Push never recommits', async () => {
    const h = install(staged());
    h.ipc.on('stack_git_push', () => { throw new Error('non-ff'); });
    let refreshed = 0;
    await mount(h, { onRefresh: () => { refreshed += 1; } });
    await type('msg');
    await fireEvent.click(btn('Commit & Push'));
    await screen.findByText(/Pushing failed: non-ff/);
    expect(mutations(h)).toEqual(['stack_git_commit', 'stack_git_push']);
    expect(message().value).toBe('');
    expect(refreshed).toBe(1);
    h.ipc.on('stack_git_push', () => ok('Pushed retry'));
    await fireEvent.click(btn('Push'));
    await screen.findByText('Pushed', { exact: true });
    expect(mutations(h)).toEqual(['stack_git_commit', 'stack_git_push', 'stack_git_push']);
  });

  it('Commit & Push success reports combined label and keeps command output expandable', async () => {
    const h = install(staged());
    await mount(h);
    await type('msg');
    await fireEvent.click(btn('Commit & Push'));
    await screen.findByText('Committed and pushed', { exact: true });
    expect(screen.getByText('Command output')).toBeTruthy();
    expect(document.body.textContent).toContain('commit out');
  });

  it('commit success with a failing parent refresh still reports success plus warning', async () => {
    const h = install(staged());
    await mount(h, { onRefresh: () => { throw new Error('parent refresh broke'); } });
    await type('msg');
    await fireEvent.click(btn('Commit'));
    await screen.findByText('Committed', { exact: true });
    await screen.findByText(/parent refresh broke/);
    expect(screen.queryByText(/Committing failed/)).toBeNull();
  });

  it('busy commit blocks repeated actions (single commit call)', async () => {
    const h = install(staged());
    await mount(h);
    const pending = deferred<unknown>();
    h.ipc.on('stack_git_commit', () => pending.promise as never);
    await type('msg');
    await fireEvent.click(btn('Commit'));
    await waitFor(() => expect(h.ipc.callsOf('stack_git_commit')).toHaveLength(1));
    expect(btn('Commit & Push').disabled).toBe(true);
    expect(btn('Push').disabled).toBe(true);
    await fireEvent.click(btn('Commit'));
    expect(h.ipc.callsOf('stack_git_commit')).toHaveLength(1);
    pending.resolve(ok('done'));
    await screen.findByText('Committed', { exact: true });
  });

  it.each([['Fetch', 'stack_git_fetch', 'Fetched'], ['Pull', 'stack_git_pull', 'Pulled'], ['Push', 'stack_git_push', 'Pushed']] as const)('%s sends folder, is busy-gated, reports success then surfaces errors', async (name, command, done) => {
    const h = install(staged());
    await mount(h);
    const pending = deferred<unknown>();
    h.ipc.on(command, () => pending.promise as never);
    await fireEvent.click(btn(name));
    await waitFor(() => expect(h.ipc.callsOf(command)).toHaveLength(1));
    expect(btn('Fetch').disabled && btn('Pull').disabled && btn('Push').disabled).toBe(true);
    pending.resolve(ok('ok'));
    await screen.findByText(done, { exact: true });
    expect(h.ipc.argsOf(command)[0]).toEqual({ folderPath: repo });
    await waitFor(() => expect(btn(name).disabled).toBe(false));
    h.ipc.on(command, () => { throw new Error('remote said no'); });
    await fireEvent.click(btn(name));
    await screen.findByText(/failed: remote said no/);
  });

  it('stash defaults the message to WIP and includes untracked files only when present', async () => {
    const h = install(makeStatus([entry('n.txt', 'untracked', 'unstaged')]));
    await mount(h);
    await fireEvent.click(btn('Stash'));
    await screen.findByText('Stashed', { exact: true });
    expect(h.ipc.argsOf('stack_git_stash')[0]).toEqual({ request: { folderPath: repo, message: 'WIP', includeUntracked: true } });
  });

  it('stash excludes untracked when none are present', async () => {
    const h = install(makeStatus([entry('a.txt', 'modified', 'unstaged')]));
    await mount(h);
    await fireEvent.click(btn('Stash'));
    await screen.findByText('Stashed', { exact: true });
    expect(h.ipc.argsOf('stack_git_stash')[0]).toEqual({ request: { folderPath: repo, message: 'WIP', includeUntracked: false } });
  });
});

describe('git panel: ignore flow', () => {
  it('only unstaged untracked rows open the ignore menu; default is the file; confirm sends the chosen absolute path', async () => {
    const h = install(makeStatus([entry('build/out/x.log', 'untracked', 'unstaged'), entry('m.txt', 'modified', 'unstaged')]));
    await mount(h);
    await fireEvent.contextMenu(rowButton('Unstaged', /m\.txt/));
    expect(screen.queryByRole('menu')).toBeNull();
    await fireEvent.contextMenu(rowButton('Unstaged', /x\.log/), { clientX: 20, clientY: 20 });
    await fireEvent.click(within(await screen.findByRole('menu', { name: 'Git file actions' })).getByRole('menuitem', { name: 'Add to .gitignore' }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Add to .gitignore' });
    const radios = within(dialog).getAllByRole('radio') as HTMLInputElement[];
    expect(radios).toHaveLength(3);
    expect(radios[2].checked).toBe(true);
    await fireEvent.click(radios[1]);
    await fireEvent.click(within(dialog).getByRole('button', { name: 'Add rule' }));
    await screen.findByText('Added to .gitignore', { exact: true });
    expect(h.ipc.argsOf('stack_git_ignore_path')).toEqual([{ request: { folderPath: repo, path: abs('build/out') } }]);
    expect(screen.queryByRole('alertdialog')).toBeNull();
  });

  it('ignore failure keeps the dialog open with the error; Escape dismisses without further mutation', async () => {
    const h = install(makeStatus([entry('x.log', 'untracked', 'unstaged')]));
    h.ipc.on('stack_git_ignore_path', () => { throw new Error('cannot write .gitignore'); });
    await mount(h);
    await fireEvent.contextMenu(rowButton('Unstaged', /x\.log/), { clientX: 5, clientY: 5 });
    await fireEvent.click(await screen.findByRole('menuitem', { name: 'Add to .gitignore' }));
    await fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Add rule' }));
    await screen.findByText(/Adding ignore rule failed: cannot write .gitignore/);
    expect(screen.getByRole('alertdialog')).toBeTruthy();
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(h.ipc.callsOf('stack_git_ignore_path')).toHaveLength(1);
  });
});
