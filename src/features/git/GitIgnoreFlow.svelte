<script lang="ts">
  import ContextMenu from '../../components/ContextMenu.svelte';
  import ContextMenuItem from '../../components/ContextMenuItem.svelte';
  import StackConfirmDialog from '../../components/StackConfirmDialog.svelte';
  import type { GitPanelCore } from './gitPanelCore.svelte';
  import type { GitStatusController } from './gitStatusController.svelte';

  type Props = { core: GitPanelCore; status: GitStatusController };
  let { core, status }: Props = $props();
</script>

{#if status.ignoreMenu}
  <ContextMenu bind:element={status.ignoreMenuElement} className="stack-git-context-menu" ariaLabel="Git file actions" style={`left:${status.ignoreMenu.x}px;top:${status.ignoreMenu.y}px`}>
    <ContextMenuItem onClick={() => status.openIgnoreConfirm()}>Add to .gitignore</ContextMenuItem>
  </ContextMenu>
{/if}

{#if status.ignoreConfirmOpen}
  <StackConfirmDialog title="Add to .gitignore" confirmLabel="Add rule" busy={core.operationBusy} initialFocus="confirm" returnFocus={status.ignoreFocusOrigin} onCancel={() => status.closeIgnoreUi()} onConfirm={() => core.detach(status.confirmIgnore())}>
    <fieldset class="stack-git-ignore-choices">
      <legend>Choose file or ancestor folder</legend>
      {#each status.ignoreChoices as choice (choice.absolutePath)}
        <label>
          <input type="radio" name="stack-git-ignore-target" value={choice.absolutePath} bind:group={status.selectedIgnorePath} />
          <span><strong>{choice.relativePath}</strong><small>{choice.kind === 'file' ? 'File' : 'Folder'}</small></span>
        </label>
      {/each}
    </fieldset>
  </StackConfirmDialog>
{/if}
