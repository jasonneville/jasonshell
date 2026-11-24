<script lang="ts">
  import GitDiffDrawer from './GitDiffDrawer.svelte';
  import GitFileStats from './GitFileStats.svelte';
  import GitPathLabel from './GitPathLabel.svelte';
  import type { GitDiffController } from './gitDiffController.svelte';
  import { commitFileStatusClass, commitFileStatusDescription, commitFileStatusSymbol, formatGitDate } from './gitFormat';
  import type { GitHistoryController } from './gitHistoryController.svelte';
  import type { GitPanelCore } from './gitPanelCore.svelte';

  type Props = { core: GitPanelCore; history: GitHistoryController; diff: GitDiffController };
  let { core, history, diff }: Props = $props();
</script>

<div class="stack-git-stream" role="list">
  <header class="stack-git-stream-header">
    <h3>History</h3>
    <span>{history.entries.length} commits</span>
  </header>
  {#if core.viewLoading && !history.entries.length}
    <div class="stack-git-empty">Loading history...</div>
  {:else if history.entries.length}
    {#each history.entries as entry (entry.commitHash)}
      <div class="stack-git-history-commit" role="listitem">
        <div class="stack-git-row-shell">
          <button type="button" class={['stack-git-stream-row', { selected: history.selectedHash === entry.commitHash }]} aria-expanded={history.selectedHash === entry.commitHash} aria-controls={`stack-git-history-files-${entry.commitHash}`} onclick={() => history.select(entry.commitHash)}>
            <code>{entry.shortHash}</code>
            <div>
              <strong title={entry.subject}>{entry.subject}</strong>
              <small>{entry.authorName} · {formatGitDate(entry.authoredAt)}</small>
            </div>
          </button>
          <div class="stack-git-row-actions">
            <button type="button" onclick={() => history.select(entry.commitHash)}>Diff</button>
          </div>
        </div>
        {#if history.selectedHash === entry.commitHash}
          <div id={`stack-git-history-files-${entry.commitHash}`} class="stack-git-history-files" role="list" aria-label={`Files in ${entry.shortHash}`}>
            {#if history.filesLoading}
              <div class="stack-git-empty">Loading commit files...</div>
            {:else if history.filesError}
              <div class="stack-git-empty stack-git-empty--error">{history.filesError}</div>
            {:else if history.files.length}
              {#each history.files as file, fileIndex (file.path)}
                <div class="stack-git-history-file-shell" role="listitem">
                  <button type="button" class="stack-git-history-file" aria-expanded={history.selectedFilePath === file.path} aria-controls={`stack-git-history-diff-${entry.commitHash}-${fileIndex}`} onclick={() => history.selectFile(file.path)}>
                    <span class={commitFileStatusClass(file.status)} role="img" aria-label={commitFileStatusDescription(file.status)} title={commitFileStatusDescription(file.status)}>{commitFileStatusSymbol(file.status)}</span>
                    <GitPathLabel path={file.relativePath} />
                    <GitFileStats label="History" additions={file.additions ?? 0} deletions={file.deletions ?? 0} />
                    <span class="stack-git-history-file__chevron" aria-hidden="true"></span>
                  </button>
                  {#if history.selectedFilePath === file.path}
                    <GitDiffDrawer id={`stack-git-history-diff-${entry.commitHash}-${fileIndex}`} file={file.relativePath} {diff} mode="file" />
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
    <div class="stack-git-empty">No commits</div>
  {/if}
</div>
