<script lang="ts">
  import GitChangeGroup from './GitChangeGroup.svelte';
  import type { GitDiffController } from './gitDiffController.svelte';
  import type { GitPanelCore } from './gitPanelCore.svelte';
  import type { GitStatusController } from './gitStatusController.svelte';

  type Props = { core: GitPanelCore; status: GitStatusController; diff: GitDiffController };
  let { core, status, diff }: Props = $props();
</script>

<div class="stack-git-change-groups" role="list">
  {#if !core.stagedEntries.length && !core.unstagedEntries.length}
    <div class="stack-git-empty">No changes, working tree clean</div>
  {/if}

  {#if core.stagedEntries.length}
    <GitChangeGroup group="staged" {core} {status} {diff} />
  {/if}

  {#if core.unstagedEntries.length}
    <GitChangeGroup group="unstaged" {core} {status} {diff} />
  {/if}
</div>
