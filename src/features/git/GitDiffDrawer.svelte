<script lang="ts">
  import GitDiffView from './GitDiffView.svelte';
  import type { GitDiffController } from './gitDiffController.svelte';

  type Props = {
    id: string;
    /** Relative path shown in the region and diff labels. */
    file: string;
    diff: GitDiffController;
    /** `live`: the changes drawer, rows only. `file`: a commit or stash file, with error and loading states. */
    mode: 'live' | 'file';
  };
  let { id, file, diff, mode }: Props = $props();

  let statusText = $derived(mode === 'live' ? null : diff.loading ? 'Loading diff...' : diff.text ? null : 'No diff content.');
</script>

<div {id} class="stack-git-change-diff-drawer" role="region" aria-label={`Diff for ${file}`}>
  {#if mode === 'file' && diff.error}<div class="stack-git-empty stack-git-empty--error">{diff.error}</div>{/if}
  <GitDiffView rows={diff.rows} gutterWidth={diff.gutterWidth} label={`Unified diff for ${file}`} {statusText} />
</div>
