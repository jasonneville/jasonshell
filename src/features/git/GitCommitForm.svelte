<script lang="ts">
  import type { GitPanelCore } from './gitPanelCore.svelte';
  import type { GitStashController } from './gitStashController.svelte';
  import type { GitStatusController } from './gitStatusController.svelte';

  type Props = { core: GitPanelCore; status: GitStatusController; stashes: GitStashController };
  let { core, status, stashes }: Props = $props();

  const MIN_HEIGHT = 38;
  const MAX_HEIGHT = 200;

  let textarea = $state.raw<HTMLTextAreaElement | null>(null);
  let blocked = $derived(!status.commitMessage.trim() || !core.canCommit || core.gitMutationBlocked);

  // Grow with the message. Runs when the message changes (typing or clearing after a commit), not on every panel update.
  $effect(() => {
    void status.commitMessage;
    if (!textarea) return;
    textarea.style.height = 'auto';
    const { scrollHeight } = textarea;
    textarea.style.height = `${Math.min(Math.max(scrollHeight, MIN_HEIGHT), MAX_HEIGHT)}px`;
    textarea.style.overflowY = scrollHeight > MAX_HEIGHT ? 'auto' : 'hidden';
  });
</script>

<form class="stack-git-commit" onsubmit={(event) => { event.preventDefault(); core.detach(status.commit(false)); }}>
  <div class="stack-git-commit-header">
    <h3>Commit</h3>
    {#if !core.canCommit}
      <span>Stage files</span>
    {/if}
  </div>

  <textarea
    id="stack-git-commit-message"
    bind:this={textarea}
    bind:value={status.commitMessage}
    aria-label="Commit message"
    disabled={core.gitMutationBlocked}
    placeholder={core.canCommit ? `${core.stagedEntries.length} staged file(s)` : 'Stage files before commit'}
    rows="1"
    onkeydown={(event) => event.stopPropagation()}
  ></textarea>

  <div class="stack-git-commit-actions">
    <button type="button" class="stack-git-commit-stash" disabled={!core.status || core.gitMutationBlocked || !core.hasDirtyWorkingTree} onclick={() => core.detach(stashes.stashChanges())}>Stash</button>
    <div class="stack-git-commit-actions__primary">
      <button type="submit" class="stack-git-button--outline" disabled={blocked}>Commit</button>
      <button type="button" class="stack-git-button--primary" disabled={blocked} onclick={() => core.detach(status.commit(true))}>Commit &amp; Push</button>
    </div>
  </div>
</form>
