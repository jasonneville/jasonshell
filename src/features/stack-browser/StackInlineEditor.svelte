<script lang="ts">
  import MeltActionButton from '../../components/melt/MeltActionButton.svelte';
  import type { StackPopup } from './popupHub.svelte';

  let { popup }: { popup: StackPopup } = $props();
  // svelte-ignore state_referenced_locally
  const { core, entryEdit } = popup;
</script>

<form
  class="inline-editor"
  onsubmit={(event) => { event.preventDefault(); entryEdit.submit(); }}
>
  <label for="stack-inline-editor">{core.createFolderDraft !== null ? 'New folder name' : 'Rename item'}</label>
  <input
    id="stack-inline-editor"
    bind:this={core.dom.editorInput}
    value={core.createFolderDraft ?? core.renameDraft ?? ''}
    oninput={(event) => entryEdit.setDraft(event.currentTarget.value)}
    onclick={(event) => event.stopPropagation()}
    onmousedown={(event) => event.stopPropagation()}
  />
  <MeltActionButton type="submit">OK</MeltActionButton>
  <MeltActionButton onClick={entryEdit.cancel}>Cancel</MeltActionButton>
</form>
