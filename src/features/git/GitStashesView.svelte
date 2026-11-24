<script lang="ts">
  import GitDiffDrawer from './GitDiffDrawer.svelte';
  import GitFileStats from './GitFileStats.svelte';
  import GitPathLabel from './GitPathLabel.svelte';
  import type { GitDiffController } from './gitDiffController.svelte';
  import { commitFileStatusClass, commitFileStatusDescription, commitFileStatusSymbol, normalizeRef, normalizeStashLabel } from './gitFormat';
  import type { GitPanelCore } from './gitPanelCore.svelte';
  import type { GitStashController } from './gitStashController.svelte';

  type Props = { core: GitPanelCore; stashes: GitStashController; diff: GitDiffController };
  let { core, stashes, diff }: Props = $props();

  function activate(event: KeyboardEvent, action: () => void) {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      action();
    }
  }
</script>

<div class="stack-git-stream" role="list">
  <header class="stack-git-stream-header">
    <h3>Stashes</h3>
    <span>{stashes.entries.length} items</span>
  </header>
  {#if core.viewLoading && !stashes.entries.length}
    <div class="stack-git-empty">Loading stashes...</div>
  {:else if stashes.entries.length}
    {#each stashes.entries as stash (normalizeRef(stash))}
      {@const stashRef = normalizeRef(stash)}
      <div class="stack-git-history-commit" role="listitem">
        <div class="stack-git-row-shell">
          <button type="button" class={['stack-git-stream-row', { selected: stashes.selectedRef === stashRef }]} onclick={() => stashes.select(stashRef)} onkeydown={(event) => activate(event, () => stashes.select(stashRef))}>
            <code>{stashRef}</code>
            <div>
              <strong title={normalizeStashLabel(stash)}>{normalizeStashLabel(stash)}</strong>
              <small>{stash.branch ? `Branch ${stash.branch}` : `stash@{${stash.index}}`}</small>
            </div>
          </button>
          <div class="stack-git-row-actions">
            <button type="button" disabled={core.gitMutationBlocked} onclick={() => core.detach(stashes.apply(stashRef))}>Apply</button>
            <button type="button" disabled={core.gitMutationBlocked} onclick={() => stashes.pop(stashRef)}>Pop</button>
            <button type="button" disabled={core.gitMutationBlocked} onclick={() => stashes.drop(stashRef)}>Drop</button>
          </div>
        </div>
        {#if stashes.selectedRef === stashRef}
          <div class="stack-git-history-files stack-git-stash-files" role="list" aria-label={`Files in ${normalizeStashLabel(stash)}`}>
            {#if stashes.filesError}<div class="stack-git-empty stack-git-empty--error">{stashes.filesError}</div>{/if}
            {#if stashes.filesLoading && !stashes.files.length}
              <div class="stack-git-empty">Loading stash files...</div>
            {:else if stashes.files.length}
              {#each stashes.files as file, fileIndex (file.path)}
                <div class="stack-git-history-file-shell stack-git-stash-file-shell" role="listitem">
                  <button type="button" class={['stack-git-history-file stack-git-stash-file', { selected: stashes.selectedFilePath === file.path }]} aria-expanded={stashes.selectedFilePath === file.path} aria-controls={`stack-git-stash-diff-${stashRef}-${fileIndex}`} onclick={() => stashes.selectFile(file.path)} onkeydown={(event) => activate(event, () => stashes.selectFile(file.path))}>
                    <span class={commitFileStatusClass(file.status)} role="img" aria-label={commitFileStatusDescription(file.status)} title={commitFileStatusDescription(file.status)}>{commitFileStatusSymbol(file.status)}</span>
                    <GitPathLabel path={file.relativePath} />
                    <GitFileStats label="Stash" additions={file.additions ?? 0} deletions={file.deletions ?? 0} />
                    <span class="stack-git-history-file__chevron" aria-hidden="true"></span>
                  </button>
                  {#if stashes.selectedFilePath === file.path}
                    <GitDiffDrawer id={`stack-git-stash-diff-${stashRef}-${fileIndex}`} file={file.relativePath} {diff} mode="file" />
                  {/if}
                </div>
              {/each}
            {:else}
              <div class="stack-git-empty">No files changed</div>
            {/if}
          </div>
        {/if}
      </div>
    {/each}
  {:else}
    <div class="stack-git-empty">No stashes</div>
  {/if}
</div>
