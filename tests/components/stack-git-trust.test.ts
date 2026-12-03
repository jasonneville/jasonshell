// SEC-03 repository-trust flow in the Stack Browser Git panel (RED until implemented).
//
// Contract: a Git action rejecting with IpcError code `unauthorized` and
// details.kind `repositoryTrustRequired` opens the cancel-first StackConfirmDialog
// listing human-readable reasons. Confirm ("Trust and run") calls
// `trust_stack_git_repository` with the flat args { path, trustToken } and retries the
// same action exactly once. Cancel runs nothing and shows no error. A failed trust call
// shows its error and never retries.
//
// Seam the implementation must add: `GitApi.trustStackGitRepository(path, trustToken)`
// (src/features/git/gitApi.ts + src/lib/stackPopup.ts wrapper around the generated
// `IPC_COMMANDS.trustStackGitRepository` = 'trust_stack_git_repository').
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { child, installPushFixture, ledger, overrides, resetBridge, status } from '../browser/stack-mouse/bridge';

vi.mock('@tauri-apps/api/core', async () => import('../browser/stack-mouse/bridge'));
vi.mock('@tauri-apps/api/event', async () => import('../browser/stack-mouse/bridge'));
vi.mock('@tauri-apps/api/window', async () => import('../browser/stack-mouse/bridge'));
import StackGitPanel from '../../src/components/StackGitPanel.svelte';

beforeEach(() => {
  resetBridge();
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} });
});
afterEach(() => vi.unstubAllGlobals());

const TOKEN = 'tok-1';
const trustRequired = (reasons: string, token = TOKEN) => ({
  code: 'unauthorized',
  message: 'Repository trust required',
  details: { kind: 'repositoryTrustRequired', reasons, trustToken: token }
});
const ok = (summary: string) => ({ repositoryRoot: child, summary, output: '' });
const calls = (...commands: string[]) => ledger.filter(({ command }) => commands.includes(command));
const names = (...commands: string[]) => calls(...commands).map(({ command }) => command);
const button = (name: string | RegExp) => screen.getByRole('button', { name }) as HTMLButtonElement;
const GIT_MUTATIONS = [
  'stack_git_commit', 'stack_git_push', 'stack_git_fetch', 'stack_git_pull', 'stack_git_add_paths',
  'stack_git_unstage_paths', 'stack_git_stash_apply', 'trust_stack_git_repository'
];

async function mountPanel(staged = true) {
  installPushFixture();
  render(StackGitPanel, {
    folderPath: child,
    initialStatus: { ...status, entries: status.entries.map((entry) => ({ ...entry, staged, unstaged: !staged })) },
    onRefresh: () => {}
  });
  if (staged) await fireEvent.input(screen.getByRole('textbox', { name: 'Commit message' }), { target: { value: 'trust fixture' } });
}

/** First call of `command` is refused for trust; later calls succeed. `trust` resolves unless overridden. */
function rejectFirst(command: string, reasons = 'hooks:pre-commit\nconfig:core.sshCommand', summary = 'Done') {
  let first = true;
  overrides.set(command, () => {
    if (first) { first = false; throw trustRequired(reasons); }
    return ok(summary);
  });
  overrides.set('trust_stack_git_repository', () => undefined);
}

const seen = async (text: string) => expect((await screen.findAllByText(text, { exact: true })).length).toBeGreaterThan(0);
const dialog = () => screen.findByRole('alertdialog');

const actions: { label: string; click: () => Promise<unknown>; command: string; staged?: boolean; done: string }[] = [
  { label: 'Push', command: 'stack_git_push', done: 'Pushed', click: () => fireEvent.click(button('Push')) },
  { label: 'Fetch', command: 'stack_git_fetch', done: 'Fetched', click: () => fireEvent.click(button('Fetch')) },
  { label: 'Pull', command: 'stack_git_pull', done: 'Pulled', click: () => fireEvent.click(button('Pull')) },
  { label: 'Commit', command: 'stack_git_commit', done: 'Committed', click: () => fireEvent.click(button('Commit')) },
  { label: 'Stage all', command: 'stack_git_add_paths', staged: false, done: 'Staged', click: () => fireEvent.click(button('Stage all unstaged files')) },
  { label: 'Unstage all', command: 'stack_git_unstage_paths', done: 'Unstaged', click: () => fireEvent.click(button('Unstage all staged files')) }
];

describe.each(actions)('trust gate: $label', ({ label, command, staged, done, click }) => {
  it('opens a cancel-first confirm with readable reasons, then trusts and retries exactly once', async () => {
    await mountPanel(staged ?? true);
    rejectFirst(command, 'hooks:pre-commit\nconfig:core.sshCommand\nremovableDrive', done);
    await click();

    const confirm = await dialog();
    expect(confirm.textContent).toMatch(/hook/i);
    expect(confirm.textContent).toMatch(/sshCommand/i);
    expect(confirm.textContent).toMatch(/removable/i);
    expect(confirm.textContent).not.toContain(TOKEN);
    // StackConfirmDialog focuses its initial button after a tick (same pattern as stack-git-mouse-navigation).
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Cancel' })));
    expect(calls('trust_stack_git_repository')).toHaveLength(0);
    expect(calls(command)).toHaveLength(1);

    await fireEvent.click(screen.getByRole('button', { name: /^Trust and run/i }));
    await seen(done);

    expect(names(command, 'trust_stack_git_repository')).toEqual([command, 'trust_stack_git_repository', command]);
    expect(calls('trust_stack_git_repository')[0].args).toEqual({ path: child, trustToken: TOKEN });
    expect(calls(command)[1].args).toEqual(calls(command)[0].args);
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(screen.queryByText(new RegExp(`${label}.*failed`, 'i'))).toBeNull();
  });

  it('cancel runs nothing further and shows no error', async () => {
    await mountPanel(staged ?? true);
    rejectFirst(command, 'config:credential.helper', done);
    await click();
    await dialog();
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));

    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(calls('trust_stack_git_repository')).toHaveLength(0);
    expect(calls(command)).toHaveLength(1);
    expect(screen.queryByText(/failed/i)).toBeNull();
    // The panel is usable again afterwards.
    // The push fixture's status refresh always reports staged rows, so after the mount refresh lands the bulk
    // control for "Stage all" is the staged group's one; either bulk control must be usable again.
    const again = label === 'Stage all' || label === 'Unstage all' ? /^(Stage all unstaged|Unstage all staged) files$/ : label;
    expect(button(again).disabled).toBe(false);
  });

  it('a failed trust call shows its error and does not retry', async () => {
    await mountPanel(staged ?? true);
    rejectFirst(command, 'hooks:pre-push', done);
    overrides.set('trust_stack_git_repository', () => { throw new Error('fixture trust rejected'); });
    await click();
    await dialog();
    await fireEvent.click(screen.getByRole('button', { name: /^Trust and run/i }));

    await screen.findByText(/fixture trust rejected/);
    expect(calls('trust_stack_git_repository')).toHaveLength(1);
    expect(calls(command)).toHaveLength(1);
  });

  it('a stale token surfaces as an error; the action is retried only once per confirmation', async () => {
    await mountPanel(staged ?? true);
    overrides.set(command, () => { throw trustRequired('hooks:pre-commit'); });
    overrides.set('trust_stack_git_repository', () => undefined);
    await click();
    await dialog();
    await fireEvent.click(screen.getByRole('button', { name: /^Trust and run/i }));

    await waitFor(() => expect(calls(command)).toHaveLength(2));
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(calls(command)).toHaveLength(2);
    expect(calls('trust_stack_git_repository')).toHaveLength(1);
  });
});

describe('trust gate: details', () => {
  it('Commit & Push: trust on the commit retries commit once, then pushes', async () => {
    await mountPanel();
    rejectFirst('stack_git_commit', 'hooks:pre-commit');
    overrides.set('stack_git_push', () => ok('Pushed'));
    await fireEvent.click(button('Commit & Push'));
    await dialog();
    await fireEvent.click(screen.getByRole('button', { name: /^Trust and run/i }));
    await seen('Committed and pushed');
    expect(names(...GIT_MUTATIONS)).toEqual(['stack_git_commit', 'trust_stack_git_repository', 'stack_git_commit', 'stack_git_push']);
  });

  it('Commit & Push: trust required only at push retries push only, never recommits', async () => {
    await mountPanel();
    overrides.set('stack_git_commit', () => ok('Commit created'));
    rejectFirst('stack_git_push', 'hooks:pre-push', 'Pushed');
    await fireEvent.click(button('Commit & Push'));
    await dialog();
    await fireEvent.click(screen.getByRole('button', { name: /^Trust and run/i }));
    await waitFor(() => expect(names(...GIT_MUTATIONS)).toEqual(['stack_git_commit', 'stack_git_push', 'trust_stack_git_repository', 'stack_git_push']));
    expect(calls('stack_git_commit')).toHaveLength(1);
  });

  it('Commit & Push cancel at the push stage keeps the commit result and never retries push', async () => {
    await mountPanel();
    overrides.set('stack_git_commit', () => ok('Commit created'));
    overrides.set('stack_git_push', () => { throw trustRequired('hooks:pre-push'); });
    await fireEvent.click(button('Commit & Push'));
    await dialog();
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(names(...GIT_MUTATIONS)).toEqual(['stack_git_commit', 'stack_git_push']);
    expect((screen.getByRole('textbox', { name: 'Commit message' }) as HTMLTextAreaElement).value).toBe('');
  });

  it.each([
    ['removableDrive', /removable/i],
    ['networkDrive', /network/i],
    ['config:core.sshCommand', /sshCommand/i],
    ['config:credential.helper', /credential/i],
    ['config:core.hooksPath', /hooksPath/i],
    ['hooks:pre-push', /pre-push/i],
    ['submodules', /submodules/i],
    ['submodules:too-many', /too many submodules/i]
  ])('reason code %s is shown in readable form, not as a raw code or token', async (reason, pattern) => {
    await mountPanel();
    rejectFirst('stack_git_push', reason);
    await fireEvent.click(button('Push'));
    const confirm = await dialog();
    expect(confirm.textContent).toMatch(pattern);
    expect(confirm.textContent).not.toContain('repositoryTrustRequired');
  });

  // SEC-03 G3: exact labels (describeTrustReason in src/features/git/gitFormat.ts).
  it.each([
    ['submodules', 'The repository contains submodules, whose Git hooks and config can run programs.'],
    ['submodules:too-many', 'The repository has too many submodules to inspect, and some of them may run programs.']
  ])('submodule reason %s renders its readable sentence, never the raw code', async (reason, sentence) => {
    await mountPanel();
    rejectFirst('stack_git_push', reason);
    await fireEvent.click(button('Push'));
    const confirm = await dialog();
    expect(confirm.textContent).toContain(sentence);
    // The raw code token must not appear as its own word (the sentence legitimately says "submodules").
    expect(confirm.textContent).not.toMatch(/submodules:|submodules(?!,| to inspect)/);
    expect(confirm.textContent).not.toContain('too-many');
    expect(confirm.textContent).not.toContain('other settings that can run programs');
  });

  it('submodules:uninspectable renders its exact readable sentence, never the raw code', async () => {
    await mountPanel();
    rejectFirst('stack_git_push', 'submodules:uninspectable');
    await fireEvent.click(button('Push'));
    const confirm = await dialog();
    expect(confirm.textContent).toContain('The repository has submodules that cannot be fully inspected, and some of them may run programs.');
    expect(confirm.textContent).not.toContain('submodules:');
    expect(confirm.textContent).not.toContain('uninspectable');
    expect(confirm.textContent).not.toContain('other settings that can run programs');
  });

  it('uninspectable reason: refused, trusted, retry succeeds and shows success, not trust required', async () => {
    await mountPanel();
    rejectFirst('stack_git_push', 'submodules:uninspectable\nsubmodules', 'Pushed');
    await fireEvent.click(button('Push'));
    await dialog();
    await fireEvent.click(screen.getByRole('button', { name: /^Trust and run/i }));
    await seen('Pushed');
    expect(names('stack_git_push', 'trust_stack_git_repository')).toEqual(['stack_git_push', 'trust_stack_git_repository', 'stack_git_push']);
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(screen.queryByText(/Repository trust required/i)).toBeNull();
    expect(screen.queryByText(/failed/i)).toBeNull();
  });

  it('other unauthorized errors and plain failures show an error and never open the trust dialog', async () => {
    await mountPanel();
    overrides.set('stack_git_push', () => { throw { code: 'unauthorized', message: 'Window not allowed', details: { kind: 'somethingElse' } }; });
    await fireEvent.click(button('Push'));
    await screen.findByText(/Pushing failed: Window not allowed/);
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(calls('trust_stack_git_repository')).toHaveLength(0);

    overrides.set('stack_git_push', () => { throw { code: 'internal', message: 'boom', details: { kind: 'repositoryTrustRequired', trustToken: 'x', reasons: 'removableDrive' } }; });
    await fireEvent.click(button('Push'));
    await screen.findByText(/Pushing failed: boom/);
    expect(screen.queryByRole('alertdialog')).toBeNull();
  });

  it('a risk-free repository never prompts and never calls trust', async () => {
    await mountPanel();
    overrides.set('stack_git_push', () => ok('Pushed'));
    await fireEvent.click(button('Push'));
    await seen('Pushed');
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(calls('trust_stack_git_repository')).toHaveLength(0);
    expect(calls('stack_git_push')).toHaveLength(1);
  });

  it('stash apply (runOperation family) uses the same trust flow', async () => {
    await mountPanel();
    rejectFirst('stack_git_stash_apply', 'hooks:post-merge', 'Applied stash');
    await fireEvent.click(screen.getByRole('tab', { name: /Stashes/i }));
    await fireEvent.click(await screen.findByRole('button', { name: 'Apply' }));
    await dialog();
    await fireEvent.click(screen.getByRole('button', { name: /^Trust and run/i }));
    await seen('Applied stash');
    expect(names('stack_git_stash_apply', 'trust_stack_git_repository')).toEqual(['stack_git_stash_apply', 'trust_stack_git_repository', 'stack_git_stash_apply']);
  });

  it('trust confirm button is disabled while the trust call is in flight (no double trust)', async () => {
    await mountPanel();
    rejectFirst('stack_git_push', 'hooks:pre-push', 'Pushed');
    let release!: () => void;
    overrides.set('trust_stack_git_repository', () => new Promise<void>((resolve) => { release = resolve; }));
    await fireEvent.click(button('Push'));
    await dialog();
    const confirm = screen.getByRole('button', { name: /^Trust and run/i });
    await fireEvent.click(confirm);
    await fireEvent.click(confirm);
    await waitFor(() => expect(calls('trust_stack_git_repository')).toHaveLength(1));
    release();
    await seen('Pushed');
    expect(calls('trust_stack_git_repository')).toHaveLength(1);
    expect(calls('stack_git_push')).toHaveLength(2);
  });
});

describe('trust gate: branch delete', () => {
  it('delete branch (runOperation) shows the trust dialog after the delete confirm and retries once', async () => {
    await mountPanel();
    rejectFirst('stack_git_delete_branch', 'hooks:pre-commit', 'Deleted branch topic');
    await fireEvent.click(await screen.findByRole('button', { name: /^Branch / }));
    await fireEvent.click(await screen.findByRole('button', { name: 'Delete local branch topic' }));
    await fireEvent.click(await screen.findByRole('button', { name: 'Confirm' }));
    await waitFor(() => expect(calls('stack_git_delete_branch')).toHaveLength(1));
    await screen.findByRole('button', { name: /^Trust and run/i });
    expect(calls('trust_stack_git_repository')).toHaveLength(0);
    await fireEvent.click(screen.getByRole('button', { name: /^Trust and run/i }));
    await waitFor(() => expect(calls('stack_git_delete_branch')).toHaveLength(2));
    expect(names('stack_git_delete_branch', 'trust_stack_git_repository')).toEqual(['stack_git_delete_branch', 'trust_stack_git_repository', 'stack_git_delete_branch']);
    expect(calls('trust_stack_git_repository')[0].args).toEqual({ path: child, trustToken: TOKEN });
    expect(calls('stack_git_delete_branch')[1].args).toEqual(calls('stack_git_delete_branch')[0].args);
  });

  it('cancelling the trust dialog does not retry the delete and shows no failure', async () => {
    await mountPanel();
    rejectFirst('stack_git_delete_branch', 'config:core.sshCommand', 'Deleted branch topic');
    await fireEvent.click(await screen.findByRole('button', { name: /^Branch / }));
    await fireEvent.click(await screen.findByRole('button', { name: 'Delete local branch topic' }));
    await fireEvent.click(await screen.findByRole('button', { name: 'Confirm' }));
    await screen.findByRole('button', { name: /^Trust and run/i });
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(calls('stack_git_delete_branch')).toHaveLength(1);
    expect(calls('trust_stack_git_repository')).toHaveLength(0);
    expect(screen.queryByText(/failed/i)).toBeNull();
  });
});
