<script lang="ts">
  import GitBranchCreateForm from './GitBranchCreateForm.svelte';
  import { isCurrentBranch, normalizeBranchLabel } from './gitFormat';
  import type { GitPanelController } from './gitPanelController.svelte';

  let { panel }: { panel: GitPanelController } = $props();
  const { core, branches } = $derived(panel);

  let current = $derived(core.currentBranchLabel);

  // Keep the dropdown inside the panel: re-measure when the panel or the picker is resized.
  $effect(() => {
    const picker = branches.pickerElement;
    if (!branches.dropdownOpen || !picker) return;
    const panelElement = picker.closest<HTMLElement>('.stack-git-panel');
    const observer = new ResizeObserver(() => branches.updateDropdownMaxHeight());
    if (panelElement) observer.observe(panelElement);
    observer.observe(picker);
    return () => observer.disconnect();
  });
</script>

<svelte:window onresize={() => { if (branches.dropdownOpen) branches.updateDropdownMaxHeight(); }} />

<div class="stack-git-branch-picker" bind:this={branches.pickerElement} onfocusout={(event) => panel.handlePickerFocusout(event)}>
  <button bind:this={branches.pickerButton} type="button" class="stack-git-branch-selector" aria-label={`Branch ${current}`} aria-expanded={branches.dropdownOpen} aria-controls="stack-git-branch-dropdown" title={current} disabled={core.gitMutationBlocked} onclick={() => branches.toggleDropdown()}>
    <span class="stack-git-branch-selector__icon" aria-hidden="true">⑂</span>
    <span class="stack-git-branch-selector__label">{current}</span>
  </button>

  {#if branches.dropdownOpen}
    <div id="stack-git-branch-dropdown" bind:this={branches.dropdownElement} class="stack-git-branch-dropdown" aria-label="Branch picker" role="region" style:--stack-git-branch-dropdown-max-height={branches.dropdownMaxHeight}>
      {#if branches.deleteErrorMessage}
        <div class="stack-git-empty stack-git-branch-dropdown__state stack-git-branch-dropdown__state--error">{branches.deleteErrorMessage}</div>
      {/if}
      {#if core.branchLoading && !branches.branches.length}
        <div class="stack-git-empty stack-git-branch-dropdown__state">Loading branches...</div>
      {:else if core.errorMessage && !branches.branches.length}
        <div class="stack-git-empty stack-git-branch-dropdown__state stack-git-branch-dropdown__state--error">{core.errorMessage}</div>
      {:else if branches.branches.length}
        <section class="stack-git-branch-group">
          <header class="stack-git-branch-group__header">
            <span>Local branches</span>
            <span>{branches.local.length}</span>
          </header>

          {#if branches.local.length}
            <div class="stack-git-branch-list" role="list">
              {#each branches.local as branch (branch.name)}
                {@const isCurrent = isCurrentBranch(branch, current)}
                <div class="stack-git-branch-row-wrap">
                  <button
                    type="button"
                    class={['stack-git-branch-row', { selected: branches.selectedName === branch.name, current: isCurrent }]}
                    aria-current={isCurrent ? 'page' : undefined}
                    disabled={isCurrent || core.gitMutationBlocked}
                    onclick={() => core.detach(branches.checkout(branch.name))}
                  >
                    <code>{isCurrent ? '*' : 'loc'}</code>
                    <div>
                      <strong title={normalizeBranchLabel(branch)}>{normalizeBranchLabel(branch)}</strong>
                      <small>{isCurrent ? 'Current branch' : 'Local branch'}</small>
                    </div>
                    {#if branch.checkedOutElsewhere}
                      <span class="stack-git-branch-row__worktree" title={`Checked out in another worktree: ${branch.checkedOutElsewherePath ?? 'Unknown path'}`}>Other worktree</span>
                    {:else}
                      <span class="stack-git-branch-row__state">{isCurrent ? 'Current' : 'Checkout'}</span>
                    {/if}
                  </button>
                  {#if !isCurrent}
                    <button
                      type="button"
                      class="stack-git-branch-delete"
                      data-stack-git-branch-delete={branch.name}
                      aria-label={`Delete local branch ${normalizeBranchLabel(branch)}`}
                      title={`Delete local branch ${normalizeBranchLabel(branch)}`}
                      disabled={core.gitMutationBlocked}
                      onclick={() => branches.requestDelete(branch)}
                    >
                      <svg aria-hidden="true" viewBox="0 0 24 24" width="14" height="14">
                        <path d="M9 3h6l1 2h4v2H4V5h4l1-2Zm-2 6h10l-1 11H8L7 9Zm3 2v7h2v-7h-2Zm4 0v7h2v-7h-2Z" fill="currentColor"></path>
                      </svg>
                    </button>
                  {/if}
                </div>
              {/each}
            </div>
          {:else}
            <div class="stack-git-empty stack-git-branch-dropdown__state">No local branches</div>
          {/if}
        </section>

        <section class="stack-git-branch-group">
          <header class="stack-git-branch-group__header">
            <span>Remote branches</span>
            <span>{branches.remote.length}</span>
          </header>

          {#if branches.remote.length}
            <div class="stack-git-branch-list" role="list">
              {#each branches.remote as branch (branch.name)}
                {@const isCurrent = isCurrentBranch(branch, current)}
                <button
                  type="button"
                  class={['stack-git-branch-row', { selected: branches.selectedName === branch.name, current: isCurrent }]}
                  aria-current={isCurrent ? 'page' : undefined}
                  disabled={isCurrent || core.gitMutationBlocked}
                  onclick={() => core.detach(branches.checkout(branch.name))}
                >
                  <code>{branch.remote ? 'rem' : 'loc'}</code>
                  <div>
                    <strong title={normalizeBranchLabel(branch)}>{normalizeBranchLabel(branch)}</strong>
                    <small>{isCurrent ? 'Current branch' : 'Remote branch'}</small>
                  </div>
                  <span class="stack-git-branch-row__state">{isCurrent ? 'Current' : 'Checkout'}</span>
                </button>
              {/each}
            </div>
          {:else}
            <div class="stack-git-empty stack-git-branch-dropdown__state">No remote branches</div>
          {/if}
        </section>

        <GitBranchCreateForm {core} {branches} variant="dropdown" />
      {:else}
        <div class="stack-git-empty stack-git-branch-dropdown__state">No branches loaded</div>
      {/if}
    </div>
  {/if}
</div>
