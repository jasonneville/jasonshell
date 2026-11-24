// Shared fixture for StackGitPanel behaviour tests. Mocks only the tauri boundary (via tests/components/setup.ts).
import { render, screen, waitFor } from '@testing-library/svelte';
import { expect } from 'vitest';
import { createMockEvents, createMockIpc } from './mockIpc';
import { tauriMocks } from '../components/setup';
import StackGitPanel from '../../src/components/StackGitPanel.svelte';
import type { StackGitFileStatus, StackGitStatus } from '../../src/lib/stackPopup';

export const repo = 'C:\\repo';
export const abs = (name: string) => `${repo}\\${name.replaceAll('/', '\\')}`;
export function entry(name: string, kind: StackGitFileStatus['status'], where: 'staged' | 'unstaged' | 'both', extra: Partial<StackGitFileStatus> = {}): StackGitFileStatus {
  return { path: abs(name), relativePath: name, status: kind, staged: where !== 'unstaged', unstaged: where !== 'staged', ...extra };
}
export function makeStatus(entries: StackGitFileStatus[], extra: Partial<StackGitStatus> = {}): StackGitStatus {
  return { repositoryRoot: repo, branch: 'main', modified: entries.length, added: 0, deleted: 0, untracked: 0, conflicts: 0, entries, ...extra };
}
export const ok = (summary: string, output = '') => ({ repositoryRoot: repo, summary, output });
export function deferred<T = unknown>() {
  let resolve!: (value: T) => void; let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}
export const sampleDiff = 'diff --git a/draft.txt b/draft.txt\nindex 111..222 100644\n--- a/draft.txt\n+++ b/draft.txt\n@@ -1,2 +1,2 @@\n ctx line\n-old line\n+new line';

export type Harness = ReturnType<typeof install>;
export function install(initial: StackGitStatus | null) {
  const state = { status: initial as StackGitStatus | null };
  const ipc = createMockIpc({
    get_stack_git_status: () => state.status,
    stack_git_diff: () => ({ repositoryRoot: repo, path: '', staged: false, content: sampleDiff }),
    stack_git_log: () => ({ repositoryRoot: repo, entries: [] }),
    stack_git_stashes: () => ({ repositoryRoot: repo, entries: [] }),
    stack_git_branches: () => ({ repositoryRoot: repo, currentBranch: 'main', branches: [] }),
    stack_git_add_paths: () => ok('Staged ok'),
    stack_git_unstage_paths: () => ok('Unstaged ok'),
    stack_git_revert_paths: () => ok('Reverted ok'),
    stack_git_commit: () => ok('Commit created', 'commit out'),
    stack_git_push: () => ok('Pushed ok'),
    stack_git_fetch: () => ok('Fetched ok'),
    stack_git_pull: () => ok('Pulled ok'),
    stack_git_ignore_path: () => ok('Ignored ok'),
    stack_git_stash: () => ok('Stashed ok'),
    stack_git_stash_apply: () => ok('Applied ok'),
    stack_git_stash_pop: () => ok('Popped ok'),
    stack_git_stash_drop: () => ok('Dropped ok'),
    stack_git_checkout_branch: () => ok('Checked out ok'),
    stack_git_create_branch: () => ok('Branch created ok'),
    stack_git_delete_branch: () => ok('Branch deleted ok'),
    stack_git_commit_files: () => ({ repositoryRoot: repo, commitHash: '', files: [] }),
    stack_git_commit_file_diff: () => ({ repositoryRoot: repo, commitHash: '', path: '', content: sampleDiff }),
    stack_git_stash_files: () => ({ repositoryRoot: repo, stashRef: '', files: [] }),
    stack_git_stash_file_diff: () => ({ repositoryRoot: repo, stashRef: '', path: '', content: sampleDiff }),
  });
  const events = createMockEvents();
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(ipc.invoke);
  tauri.listen.mockImplementation(events.listen);
  return { ipc, state, events };
}

export async function mount(h: Harness, props: Record<string, unknown> = {}) {
  const view = render(StackGitPanel, { folderPath: repo, initialStatus: h.state.status, ...props });
  await screen.findByRole('region', { name: 'Git panel' });
  await waitFor(() => expect(h.ipc.callsOf('get_stack_git_status').length).toBeGreaterThan(0));
  await waitFor(() => expect(screen.getByRole('region', { name: 'Git panel' }).getAttribute('aria-busy')).toBe('false'));
  return view;
}
export const MUTATION = /^stack_git_(add|unstage|revert|commit|push|fetch|pull|ignore|stash$|stash_(apply|pop|drop)|checkout|create|delete)/;
export const mutations = (h: Harness) => h.ipc.calls.filter(({ command }) => MUTATION.test(command)).map(({ command }) => command);
