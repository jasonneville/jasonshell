<script lang="ts">
  import MeltActionButton from '../../components/melt/MeltActionButton.svelte';
  import MaterialSymbolIcon from '../../components/icons/MaterialSymbolIcon.svelte';
  import { stackGitSummaryAriaLabel, stackGitSummaryParts } from './gitBadges';
  import { operationProgressValue, operationStatusText } from './operationProgress';
  import type { StackPopup } from './popupHub.svelte';

  let { popup }: { popup: StackPopup } = $props();
  // svelte-ignore state_referenced_locally
  const { core, path, routing, listing, ops, git, watch, icons, entryEdit, entryActions, exit, viewport, spread } = popup;

  const viewModes = [
    { mode: 'auto', label: 'Auto', name: 'Auto view' },
    { mode: 'spread', label: 'Spread', name: 'Spread view' },
    { mode: 'details', label: 'Details', name: 'Details view' }
  ] as const;

  const statusClass = $derived({
    error: !!core.errorMessage || !!git.errorMessage || !!watch.errorMessage || core.activeOperation?.phase === 'failed',
    info: !core.errorMessage && !git.errorMessage && !watch.errorMessage
  });
  const selectedIsFolder = $derived(core.selectedEntry?.entryType === 'Folder');
  const gitParts = $derived(stackGitSummaryParts(git.status));
  const gitDisabled = $derived(git.verifiedFolder !== core.currentPath);
</script>

<MeltActionButton
  class="stack-browser-close-button"
  ariaLabel="Close stack browser"
  tooltip="Close stack browser"
  onClick={() => exit.closePopup()}
><MaterialSymbolIcon name="close" /></MeltActionButton>

<header class="stack-toolbar">
  <div class="stack-path" title={core.currentPath}>
    <form
      class="stack-path-editor"
      aria-label="Current folder path"
      onsubmit={(event) => { event.preventDefault(); void path.submit(); }}
    >
      <div class="path-input-shell">
        <input
          bind:this={core.dom.pathInput}
          aria-label="Current folder path"
          value={path.draft}
          placeholder="Stack Browser"
          spellcheck="false"
          autocomplete="off"
          onfocus={path.handleFocus}
          onblur={path.handleBlur}
          oninput={path.handleInput}
          onkeydown={path.handleKeydown}
        />
        {#if path.inlineCompletion}
          <span class="path-inline-ghost">
            <span class="path-inline-typed" aria-hidden="true">{path.draft}</span><button
              type="button"
              class="path-inline-completion"
              aria-label={`Accept path autocomplete ${path.inlineCompletion.displayText}`}
              tabindex="-1"
              onmousedown={(event) => { event.preventDefault(); path.acceptInlineCompletion(); }}
            >{path.inlineCompletion.displayText}</button>
          </span>
        {/if}
      </div>
      {#if core.currentPath}
        {@const overflow = core.breadcrumbOverflow}
        <nav class="path-segments" aria-label="Path segments">
          {#each overflow.visibleSegments as crumb, i (crumb.path)}
            <MeltActionButton class="path-segment" ariaCurrent={crumb.path === core.currentPath ? 'page' : undefined} title={crumb.path} onClick={() => void routing.openFolder(crumb.path)}>{crumb.name}</MeltActionButton>
            {#if i === 0 && overflow.hiddenCount}
              <span class="crumb-sep">/</span>
              <span class="crumb-overflow" title={overflow.hiddenTitle} aria-label={`${overflow.hiddenCount} collapsed path segments`}>...</span>
            {/if}
            {#if i < overflow.visibleSegments.length - 1}
              <span class="crumb-sep">/</span>
            {/if}
          {/each}
        </nav>
      {/if}
      {#if git.status}
        {@const gitStatus = git.status}
        <div class="stack-git-summary" aria-label={stackGitSummaryAriaLabel(gitStatus)}>
          <button type="button" class="stack-git-branch" disabled={gitDisabled} onclick={() => git.openStatusPopup('all')}>{gitStatus.branch}</button>
          {#if gitParts.length}
            {#each gitParts as part (part.status)}
              <button type="button" class={`stack-git-count git-status-${part.status}`} disabled={gitDisabled} title={part.title} onclick={() => git.openStatusPopup(part.status)}>{part.label}</button>
            {/each}
          {:else}
            <button type="button" class="stack-git-clean" disabled={gitDisabled} onclick={() => git.openStatusPopup('all')}>clean</button>
          {/if}
          {#if gitStatus.remoteRepositoryUrl}
            <button
              type="button"
              class="stack-git-remote-link"
              disabled={gitDisabled}
              title={`Open remote repository ${gitStatus.remoteRepositoryUrl}`}
              aria-label="Open remote repository in browser"
              onclick={() => void git.openRemoteRepository(gitStatus.remoteRepositoryUrl)}
            >↗</button>
          {/if}
        </div>
      {/if}
    </form>
  </div>
  <div class="stack-actions">
    <MeltActionButton class="stack-action-icon-button" ariaLabel="Back" tooltip="Back" disabled={!core.canGoBack} onClick={() => void routing.navigateHistory(-1)}><MaterialSymbolIcon name="arrow_back" /></MeltActionButton>
    <MeltActionButton class="stack-action-icon-button" ariaLabel="Forward" tooltip="Forward" disabled={!core.canGoForward} onClick={() => void routing.navigateHistory(1)}><MaterialSymbolIcon name="arrow_forward" /></MeltActionButton>
    <MeltActionButton class="stack-action-icon-button" ariaLabel="Refresh" tooltip="Refresh" onClick={() => void listing.refreshCurrentFolder()}><MaterialSymbolIcon name="refresh" /></MeltActionButton>
    <MeltActionButton class="stack-action-icon-button" ariaLabel={core.undoLabel} tooltip={`${core.undoLabel} (Ctrl+Z)`} disabled={!core.canUndoMove} onKeyDown={(event) => { if (event.key === 'Enter') event.stopPropagation(); }} onClick={() => void ops.undoLast()}>
      <svg viewBox="0 -960 960 960" width="16" height="16" fill="currentColor" aria-hidden="true" focusable="false">
        <path d="M280-200v-80h284q65 0 110.5-44T720-432q0-64-45.5-108T564-584H312l104 104-56 56-200-200 200-200 56 56-104 104h252q98 0 167 67t69 165q0 98-69 165t-167 67H280Z" />
      </svg>
    </MeltActionButton>
    <MeltActionButton class="stack-action-icon-button" ariaLabel={selectedIsFolder ? 'Copy folder' : 'Copy selected item'} tooltip={selectedIsFolder ? 'Copy folder' : 'Copy selected item'} disabled={!core.hasSelection} onClick={() => void ops.copySelected(false)}><MaterialSymbolIcon name={selectedIsFolder ? 'folder_copy' : 'file_copy'} /></MeltActionButton>
    <MeltActionButton class="stack-action-icon-button" ariaLabel="Cut selected item" tooltip="Cut selected item" disabled={!core.hasSelection} onClick={() => void ops.copySelected(true)}><MaterialSymbolIcon name="content_cut" /></MeltActionButton>
    <MeltActionButton class="stack-action-icon-button" ariaLabel="Paste into current folder" tooltip="Paste into current folder" disabled={!core.currentPath || core.fileTransferPending || core.fileOperationBusy} onClick={() => void ops.pasteIntoCurrentFolder()}><MaterialSymbolIcon name="content_paste" /></MeltActionButton>
    <MeltActionButton class="stack-action-icon-button" ariaLabel="Rename selected item" tooltip="Rename selected item" disabled={!core.selectedEntry} onClick={entryEdit.beginRename}><MaterialSymbolIcon name="drive_file_rename" /></MeltActionButton>
    <MeltActionButton class="stack-action-icon-button" ariaLabel="Delete selected item" tooltip="Delete selected item" disabled={!core.hasSelection || core.fileTransferPending || core.fileOperationBusy} onClick={() => ops.deleteSelected()}><MaterialSymbolIcon name="delete" /></MeltActionButton>
    <MeltActionButton class="stack-action-icon-button" ariaLabel="New folder" tooltip="New folder" disabled={!core.currentPath} onClick={entryEdit.beginCreateFolder}><MaterialSymbolIcon name="create_new_folder" /></MeltActionButton>
    <MeltActionButton class="stack-action-icon-button" ariaLabel="Reveal selected item" tooltip="Reveal selected item" disabled={!core.selectedEntry} onClick={() => void entryActions.revealSelected()}><MaterialSymbolIcon name="preview" /></MeltActionButton>
    <div class="stack-pin-status">
      <MeltActionButton class="stack-action-icon-button" ariaLabel="Pin to quick bar" tooltip="Pin to quick bar" disabled={!core.currentPath} onClick={() => void entryActions.pinCurrentFolder()}><MaterialSymbolIcon name="add_location" /></MeltActionButton>
      <span class="stack-status-separator" aria-hidden="true"></span>
      <div class="stack-status" class:error={statusClass.error} class:info={statusClass.info} role="status" aria-live="polite">
        {#if core.activeOperation}
          {@const operation = core.activeOperation}
          {@const statusText = operationStatusText(operation, ops.clock)}
          <div class="stack-operation-status" title={statusText}>
            {#if operation.determinate}
              <progress
                max="1"
                value={operationProgressValue(operation)}
                aria-label={statusText}
              ></progress>
            {:else if operation.phase !== 'completed' && operation.phase !== 'failed'}
              <span class="stack-operation-spinner" aria-hidden="true"></span>
            {/if}
            <span>{statusText}</span>
            {#if (operation.operation === 'paste' || operation.operation === 'delete') && operation.error}
              <span title={operation.error}>{operation.error}</span>
            {/if}
          </div>
        {:else}
          {@const message = core.errorMessage || git.errorMessage || core.view.statusMessage}
          <span title={message}>{message}</span>
        {/if}
        {#if watch.errorMessage}
          <span title={watch.errorMessage}>{watch.errorMessage}</span>
        {/if}
        {#if ops.pasteBusyMessage}
          <span title={ops.pasteBusyMessage}>{ops.pasteBusyMessage}</span>
        {/if}
        {#if !core.activeOperation && core.loadingPath}
          <span title="Loading...">Loading...</span>
        {:else if !core.activeOperation && icons.statusMessage}
          <span title={icons.statusMessage}>{icons.statusMessage}</span>
        {/if}
      </div>
    </div>
    <div class="stack-folder-view" role="group" aria-label="Folder view">
      {#each viewModes as option (option.mode)}
        <button
          type="button"
          aria-label={option.name}
          aria-pressed={spread.mode === option.mode}
          title={option.mode === 'auto' ? `Auto view (showing ${spread.resolved === 'spread' ? 'Spread' : 'Details'})` : option.name}
          onclick={() => spread.setMode(option.mode)}
        >{option.label}</button>
      {/each}
    </div>
    <div class="stack-search">
      <div class="stack-search-input-wrapper">
        <MaterialSymbolIcon name="search" />
        <input
          bind:this={core.dom.searchInput}
          aria-label="Search current folder"
          value={core.searchQuery}
          placeholder="Search folder"
          spellcheck="false"
          autocomplete="off"
          oninput={viewport.handleSearchInput}
          onkeydown={viewport.handleSearchKeydown}
        />
        {#if core.searchQuery}
          <MeltActionButton class="stack-search-clear-button" ariaLabel="Clear search" tooltip="Clear search" onClick={viewport.clearSearch}>
            <MaterialSymbolIcon name="close" />
          </MeltActionButton>
        {/if}
      </div>
    </div>
  </div>
</header>
