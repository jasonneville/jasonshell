<script lang="ts">
  import './StackPopupSurface.css';
  import { onMount } from 'svelte';
  import StackConfirmDialog from './StackConfirmDialog.svelte';
  import StackBody from '../features/stack-browser/StackBody.svelte';
  import StackContextMenus from '../features/stack-browser/StackContextMenus.svelte';
  import StackInlineEditor from '../features/stack-browser/StackInlineEditor.svelte';
  import StackToolbar from '../features/stack-browser/StackToolbar.svelte';
  import { createStackPopup } from '../features/stack-browser/popupHub.svelte';

  // The surface is composition and wiring only. State and behaviour live in the controllers under
  // src/features/stack-browser; each view takes the whole `popup` and reads what it renders.
  const popup = createStackPopup();
  const { core, drag, menus, selection, resize, shortcuts, panes, viewport, ops, exit } = popup;

  popup.installEffects();
  onMount(() => popup.start());

  function handleDocumentVisibility() {
    if (document.hidden) {
      core.deleteConfirmation = null;
      core.popupVisibilityEpoch += 1;
      drag.cancel();
    }
  }
</script>

<svelte:window
  onkeydowncapture={drag.cancelOnEscape}
  onkeydown={(event) => { panes.handlePendingPaneEscape(event); shortcuts.handleKeydown(event); }}
  onclickcapture={drag.suppressTrailingClick}
  ondblclickcapture={drag.suppressTrailingClick}
  onpointerdowncapture={(event) => { drag.resetOnPress(event); shortcuts.handleMouseNavigation(event); }}
  onclick={() => menus.closeMenus()}
  onmousedowncapture={shortcuts.suppressMouseNavigationCompatibility}
  onauxclickcapture={shortcuts.suppressMouseNavigationCompatibility}
  onpointermove={(event) => { resize.move(event); selection.moveMarquee(event); drag.move(event); }}
  onpointerup={(event) => { resize.end(event); selection.endMarquee(event); drag.end(event); }}
  onpointercancel={(event) => { resize.end(event); selection.endMarquee(event); drag.cancelPointer(event); }}
  onlostpointercapture={drag.cancelPointer}
  onresize={() => { viewport.updateSoon(); void menus.position(); }}
/>

<svelte:document onvisibilitychange={handleDocumentVisibility} />

<section
  bind:this={core.dom.surface}
  class:resizing={!!resize.drag}
  class="stack-popup"
  aria-label="Stack browser"
  aria-busy={core.loadingPath ? 'true' : 'false'}
  oncontextmenu={menus.handleBackgroundContextMenu}
  onpointerdown={selection.beginMarquee}
>
  <StackToolbar {popup} />

  {#if core.createFolderDraft !== null || core.renameDraft !== null}
    <StackInlineEditor {popup} />
  {/if}

  <StackBody {popup} />

  <StackContextMenus {popup} />

  {#if core.deleteConfirmation}
    <StackConfirmDialog bind:this={shortcuts.deleteDialog} title={core.deleteConfirmation.title} message={core.deleteConfirmation.message} confirmLabel="Delete" tone="danger" initialFocus="cancel" dismissOnBackdrop={false} returnFocus={core.dom.detailsGrid} onCancel={ops.cancelDelete} onConfirm={() => void ops.confirmDelete()} />
  {/if}

  {#if core.pendingEditorExit}
    <StackConfirmDialog bind:this={shortcuts.exitDialog} title="Discard unsaved draft?" message="Your changes will be lost." confirmLabel="Discard" tone="danger" initialFocus="cancel" dismissOnBackdrop={false} returnFocus={exit.focusOrigin} onCancel={exit.cancel} onConfirm={() => void exit.confirm()} />
  {/if}

  <button
    type="button"
    class="stack-resize-grip"
    aria-label="Resize Stack Browser"
    title="Resize Stack Browser"
    bind:this={core.dom.resizeGrip}
    onpointerdown={resize.begin}
    onclick={(event) => event.stopPropagation()}
  ></button>
</section>
