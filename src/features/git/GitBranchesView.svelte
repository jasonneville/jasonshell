<script lang="ts">
  import GitBranchCreateForm from './GitBranchCreateForm.svelte';
  import { isCurrentBranch, normalizeBranchLabel } from './gitFormat';
  import type { GitBranchController } from './gitBranchController.svelte';
  import type { GitPanelCore } from './gitPanelCore.svelte';

  type Props = { core: GitPanelCore; branches: GitBranchController };
  let { core, branches }: Props = $props();

  let current = $derived(core.currentBranchLabel);

  function activate(event: KeyboardEvent, action: () => void) {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      action();
    }
  }
</script>

<div class="stack-git-stream" role="list">
  <header class="stack-git-stream-header">
    <h3>Branches</h3>
    <span>{branches.branches.length} items</span>
  </header>
  {#if core.dirtyCheckoutWarning}
    <div class="stack-git-warning">{core.dirtyCheckoutWarning}</div>
  {/if}
  {#if core.branchLoading && !branches.branches.length}
    <div class="stack-git-empty">Loading branches...</div>
  {:else if branches.branches.length}
    {#each branches.branches as branch (branch.name)}
      {@const isCurrent = isCurrentBranch(branch, current)}
      <div class="stack-git-row-shell" role="listitem">
        <button type="button" class={['stack-git-stream-row', { selected: branches.selectedName === branch.name }]} onclick={() => branches.select(branch.name)} onkeydown={(event) => activate(event, () => branches.select(branch.name))}>
          <code>{isCurrent ? '*' : branch.remote ? 'rem' : 'loc'}</code>
          <div>
            <strong title={normalizeBranchLabel(branch)}>{normalizeBranchLabel(branch)}</strong>
            <small>{isCurrent ? 'Current branch' : branch.remote ? 'Remote branch' : 'Local branch'}</small>
          </div>
        </button>
        <div class="stack-git-row-actions">
          <button type="button" disabled={isCurrent || core.gitMutationBlocked} onclick={() => core.detach(branches.checkout(branch.name))}>Checkout</button>
        </div>
      </div>
    {/each}
  {:else}
    <div class="stack-git-empty">No branches</div>
  {/if}

  <form class="stack-git-branch-form" onsubmit={(event) => { event.preventDefault(); core.detach(branches.checkout(branches.draft.trim())); }}>
    <label>
      <span>Checkout</span>
      <input value={branches.draft} placeholder="branch name" oninput={(event) => (branches.draft = event.currentTarget.value)} />
    </label>
    <button type="submit" disabled={!branches.draft.trim() || core.gitMutationBlocked}>Checkout</button>
  </form>

  <GitBranchCreateForm {core} {branches} variant="tab" />
</div>
