<script lang="ts">
  import MaterialSymbolIcon from '../../components/icons/MaterialSymbolIcon.svelte';
  import ContextMenu from '../../components/ContextMenu.svelte';
  import ContextMenuItem from '../../components/ContextMenuItem.svelte';
  import ContextMenuSeparator from '../../components/ContextMenuSeparator.svelte';
  import { parentStackPath } from '../../lib/stackPopupState';
  import {
    contextMenuMaxHeightCss,
    contextMenuWidthCss,
    contextSubmenuMaxHeightCss,
    contextSubmenuTopCss
  } from './contextMenuLayout';
  import { stackArchiveEntry, stackSelectedDirectoryPath, stackZipArchiveEntry } from './stackBrowserHelpers';
  import type { StackPopup } from './popupHub.svelte';

  let { popup }: { popup: StackPopup } = $props();
  // svelte-ignore state_referenced_locally
  const { core, menus, ops, entryEdit, entryActions, routing } = popup;

  const selected = $derived(core.selectedEntry);
  const isFile = $derived(selected?.entryType === 'File');
  const isFolder = $derived(selected?.entryType === 'Folder');
  const zipArchive = $derived(stackZipArchiveEntry(selected));
  const anyArchive = $derived(stackArchiveEntry(selected));
</script>

{#if core.rowMenu}
  {@const rowMenu = core.rowMenu}
  <div
    class="context-menu-shell"
    style={`left:${rowMenu.x}px;top:${rowMenu.y}px;--stack-context-menu-max-height:${contextMenuMaxHeightCss(rowMenu, window.innerHeight)};--stack-context-menu-left:${rowMenu.x}px;--stack-context-menu-top:${rowMenu.y}px;--stack-context-menu-width:${contextMenuWidthCss(rowMenu)};--stack-context-submenu-max-height:${contextSubmenuMaxHeightCss(rowMenu, window.innerHeight)};--stack-context-submenu-top:${contextSubmenuTopCss(rowMenu)}`}
    role="none"
    onclick={(event) => event.stopPropagation()}
    oncontextmenu={(event) => event.stopPropagation()}
    onkeydown={(event) => void menus.handleRowMenuKeydown(event)}
    onpointermove={(event) => { if (menus.elements.rowMenu?.contains(event.target as Node)) menus.handleParentMenuPointer(event); }}
    onfocusin={(event) => { if (menus.elements.rowMenu?.contains(event.target as Node) && event.target !== menus.elements.trigger) menus.closeOpenWith(); }}
    onfocusout={(event) => { if (!(event.currentTarget as HTMLElement).contains(event.relatedTarget as Node)) menus.scheduleOpenWithClose(); }}
  >
    <ContextMenu bind:element={menus.elements.rowMenu} className="context-menu context-menu-scroll" onscroll={() => void menus.position()} onpointerdown={(event) => { if (!(event.target as HTMLElement).closest('.context-submenu')) menus.closeOpenWith(); }}>
      <ContextMenuItem icon="preview" disabled={!selected} onClick={() => selected && void routing.activateEntry(selected)}>Open</ContextMenuItem>
      <div bind:this={menus.elements.submenu} class:left={menus.submenuOpensLeft} class="context-submenu" role="none" onpointerenter={() => void menus.openOpenWith()} onpointerleave={menus.scheduleOpenWithClose}>
        <button bind:this={menus.elements.trigger} class="context-menu-item submenu-trigger" type="button" role="menuitem" aria-haspopup="menu" aria-expanded={menus.openWithOpen} aria-controls="stack-open-with-menu" disabled={!isFile} onclick={() => void menus.openOpenWith()}>
          <span class="context-menu-icon"><MaterialSymbolIcon name="preview" /></span>Open with ▸
        </button>
      </div>
      <ContextMenuItem icon="file_copy" disabled={!core.hasSelection} onClick={() => void ops.copySelected(false)}>Copy</ContextMenuItem>
      <ContextMenuItem icon="content_cut" disabled={!core.hasSelection} onClick={() => void ops.copySelected(true)}>Cut</ContextMenuItem>
      <ContextMenuSeparator />
      <ContextMenuItem icon="add_location" disabled={!isFolder} onClick={() => void entryActions.pinSelectedFolder()}>Pin to Top Bar</ContextMenuItem>
      <ContextMenuItem icon="code_blocks" disabled={!isFolder} onClick={() => void entryActions.openSelectedFolderInVscode()}>Open in VS Code</ContextMenuItem>
      <ContextMenuItem disabled={!zipArchive} onClick={() => void ops.extractSelected('here')}>Extract here</ContextMenuItem>
      <ContextMenuItem disabled={!zipArchive} onClick={() => void ops.extractSelected('folder')}>Extract to folder</ContextMenuItem>
      <ContextMenuItem disabled={!anyArchive} onClick={() => void ops.extractSelected('here', 'sevenZip')}>Extract here with 7-Zip</ContextMenuItem>
      <ContextMenuItem disabled={!anyArchive} onClick={() => void ops.extractSelected('folder', 'sevenZip')}>Extract to folder with 7-Zip</ContextMenuItem>
      <ContextMenuSeparator />
      <ContextMenuItem icon="file_copy" disabled={!selected} onClick={() => void entryActions.copyText(selected?.path ?? '', 'Copy path unavailable')}>Copy Path</ContextMenuItem>
      <ContextMenuItem icon="file_copy" disabled={!selected} onClick={() => void entryActions.copyText(selected?.name ?? '', 'Copy name unavailable')}>Copy Name</ContextMenuItem>
      <ContextMenuItem icon="folder_copy" disabled={!selected} onClick={() => void entryActions.copyText(stackSelectedDirectoryPath(selected, core.currentPath, parentStackPath), 'Copy containing folder unavailable')}>Copy Containing Folder</ContextMenuItem>
      <ContextMenuItem icon="drive_file_rename" disabled={!selected} onClick={entryEdit.beginRename}>Rename</ContextMenuItem>
      <ContextMenuItem icon="delete" destructive disabled={!core.hasSelection} onClick={() => ops.deleteSelected()}>Delete</ContextMenuItem>
      <ContextMenuItem icon="folder" disabled={!selected} onClick={() => void entryActions.revealSelected()}>Reveal</ContextMenuItem>
      <ContextMenuItem icon="settings" disabled={!selected} onClick={() => void entryActions.showSelectedProperties()}>Properties</ContextMenuItem>
    </ContextMenu>
    <div class="context-submenu-region" class:open={menus.openWithOpen} class:left={menus.submenuOpensLeft} style={`left:${menus.openWithPosition.x}px;top:${menus.openWithPosition.y}px`} role="none" onpointerenter={() => menus.cancelOpenWithClose()} onpointerleave={menus.scheduleOpenWithClose}>
      <div id="stack-open-with-menu" role="none" {@attach menus.observeSubmenuContent}>
        <ContextMenu bind:element={menus.elements.submenuPanel} ariaLabel="Open with" className="context-menu context-submenu-panel">
          {#each menus.openWithCandidates as app (app.id)}
            <ContextMenuItem disabled={!isFile} onClick={() => void menus.openWithApp(app)}>{app.label}</ContextMenuItem>
          {/each}
          {#if menus.openWithStatus === 'loading'}
            <div class="open-with-status" role="status">Loading apps...</div>
          {:else if menus.openWithStatus === 'error'}
            <div class="open-with-status" role="status">Apps unavailable. Choose an app below.</div>
          {:else if menus.openWithPending}
            <div class="open-with-status" role="status">Apps ready. Reopen to view.</div>
          {:else if !menus.openWithCandidates.length}
            <div class="open-with-status" role="status">No associated apps.</div>
          {/if}
          <ContextMenuItem disabled={!isFile} onClick={() => void menus.openWithPicker()}>Choose app...</ContextMenuItem>
        </ContextMenu>
      </div>
    </div>
  </div>
{/if}

{#if core.backgroundMenu}
  {@const backgroundMenu = core.backgroundMenu}
  <ContextMenu
    className="context-menu"
    style={`left:${backgroundMenu.x}px;top:${backgroundMenu.y}px;--stack-context-menu-max-height:${contextMenuMaxHeightCss(backgroundMenu, window.innerHeight)}`}
    bind:element={menus.elements.backgroundMenu}
    onclick={(event) => event.stopPropagation()}
    oncontextmenu={(event) => event.stopPropagation()}
    onkeydown={(event) => event.key === 'Escape' && menus.closeMenus()}
  >
    <ContextMenuItem icon="file_copy" disabled={!core.hasSelection} onClick={() => void ops.copySelected(false)}>Copy</ContextMenuItem>
    <ContextMenuItem icon="content_cut" disabled={!core.hasSelection} onClick={() => void ops.copySelected(true)}>Cut</ContextMenuItem>
    <ContextMenuItem icon="drive_file_rename" disabled={!selected} onClick={entryEdit.beginRename}>Rename</ContextMenuItem>
    <ContextMenuItem icon="delete" destructive disabled={!core.hasSelection} onClick={() => ops.deleteSelected()}>Delete</ContextMenuItem>
    <ContextMenuItem icon="folder" disabled={!selected} onClick={() => void entryActions.revealSelected()}>Reveal</ContextMenuItem>
    <ContextMenuSeparator />
    <ContextMenuItem icon="create_new_folder" disabled={!core.currentPath} onClick={entryEdit.beginCreateFolder}>New Folder</ContextMenuItem>
    <ContextMenuItem disabled={!core.currentPath} onClick={() => void entryEdit.beginCreateTextFile()}>New Text File</ContextMenuItem>
    <ContextMenuItem icon="folder_copy" disabled={!core.currentPath} onClick={() => void entryActions.copyText(core.currentPath, 'Copy folder path unavailable')}>Copy Folder Path</ContextMenuItem>
    <ContextMenuItem icon="code_blocks" disabled={!core.currentPath} onClick={() => void entryActions.openCurrentFolderInVscode()}>Open in VS Code</ContextMenuItem>
    <ContextMenuItem icon="terminal" disabled={!core.currentPath} onClick={() => void entryActions.openTerminalHere()}>Open Terminal Here</ContextMenuItem>
    <ContextMenuItem icon="settings" disabled={!core.currentPath} onClick={() => void entryActions.showCurrentFolderProperties()}>Properties</ContextMenuItem>
  </ContextMenu>
{/if}
