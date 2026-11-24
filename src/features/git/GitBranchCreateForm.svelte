<script lang="ts">
  import { normalizeBranchLabel } from './gitFormat';
  import type { GitBranchController } from './gitBranchController.svelte';
  import type { GitPanelCore } from './gitPanelCore.svelte';

  type Props = { core: GitPanelCore; branches: GitBranchController; variant: 'dropdown' | 'tab' };
  let { core, branches, variant }: Props = $props();
</script>

<form
  class={['stack-git-branch-form', { 'stack-git-branch-dropdown__new-branch': variant === 'dropdown' }]}
  onsubmit={(event) => { event.preventDefault(); core.detach(branches.create()); }}
>
  {#if variant === 'dropdown'}
    <div class="stack-git-branch-form__title">Create new branch</div>
  {/if}
  <label>
    <span>{variant === 'dropdown' ? 'Branch name' : 'Create'}</span>
    <input value={branches.newBranchDraft} placeholder="new branch" oninput={(event) => (branches.newBranchDraft = event.currentTarget.value)} />
  </label>
  <label>
    <span>Source branch</span>
    <select bind:value={branches.newBranchSource}>
      {#each branches.sourceBranches as branch (branch.name)}
        <option value={branch.name}>{normalizeBranchLabel(branch)}</option>
      {/each}
    </select>
  </label>
  <button type="submit" disabled={!branches.newBranchDraft.trim() || core.gitMutationBlocked}>Create</button>
</form>
