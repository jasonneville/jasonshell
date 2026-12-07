<script lang="ts">
  import { EVENTS } from '../ipc/events';
  import './TaskPreviewSurface.css';
  import { onMount } from 'svelte';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { sanitizeIconUrl } from '../ipc/iconUrl';
  import { emitPreviewHideRequest, emitPreviewHoverEnter } from '../features/task-preview/previewEmits';
  import MeltActionButton from './melt/MeltActionButton.svelte';
  import { IconButton } from '../ui';
  import {
    closePreviewedTaskWindow,
    isNativeLiveTaskPreviewPayload,
    type TaskPreviewPayload
  } from '../lib/taskbarPreview';
  import { activateTaskWindow, requestTaskbarWindowsRefresh } from '../lib/taskbarWindows';

  let preview = $state.raw<TaskPreviewPayload | null>(null);
  let failedIconUrl = $state('');
  const previewIconUrl = $derived(sanitizeIconUrl(preview?.iconUrl?.trim() ?? ''));
  const isNativeLivePreview = $derived(preview ? isNativeLiveTaskPreviewPayload(preview) : false);
  const previewSurfaceClass = $derived(`surface preview-surface${isNativeLivePreview ? ' preview-surface-native' : ''}`);
  const previewPrimaryTitle = $derived(preview ? (preview.title || preview.processName) : '');
  const previewSecondaryText = $derived(preview && preview.processName !== previewPrimaryTitle ? preview.processName : '');

  async function requestPreviewHide(mode: 'schedule' | 'immediate', preserveGallery = false) {
    if (mode === 'immediate') {
      preview = null;
    }

    await emitPreviewHideRequest(mode, preserveGallery);
  }

  async function handlePreviewActivate() {
    if (!preview) {
      return;
    }

    try {
      // Same as a tile click on a non-active window: restore and focus at the window's own size (never maximize).
      await activateTaskWindow(preview.hwnd, false);
      await requestTaskbarWindowsRefresh();
      await requestPreviewHide('immediate');
    } catch (error) {
      console.error(`Failed to activate task window ${preview.hwnd}`, error);
    }
  }

  async function handlePreviewKeydown(event: KeyboardEvent) {
    if (event.key !== 'Enter' && event.key !== ' ') {
      return;
    }

    event.preventDefault();
    await handlePreviewActivate();
  }

  function handlePreviewPointerEnter() {
    void emitPreviewHoverEnter();
  }

  async function handlePreviewPointerLeave(event: PointerEvent) {
    const root = event.currentTarget as HTMLElement | null;
    const relatedTarget = event.relatedTarget as Node | null;
    if (root && relatedTarget && root.contains(relatedTarget)) {
      return;
    }
    await requestPreviewHide('schedule');
  }

  async function handlePreviewClose(event: MouseEvent) {
    event.preventDefault();
    event.stopPropagation();
    if (!preview) {
      return;
    }

    try {
      const preserveGallery = Boolean(preview.galleryNonce);
      await closePreviewedTaskWindow(preview.hwnd, preview.galleryNonce);
      await requestTaskbarWindowsRefresh();
      await requestPreviewHide('immediate', preserveGallery);
    } catch (error) {
      console.error(`Failed to close task window ${preview.hwnd}`, error);
    }
  }

  onMount(() => subscribeAll([
    () => listenHere<TaskPreviewPayload>(EVENTS.taskPreviewUpdate, (event) => {
      preview = event.payload;
    }),
    () => listenHere(EVENTS.taskPreviewHide, () => {
      preview = null;
    })
  ]));
</script>

<div
  class="preview-interaction-root"
  role="group"
  aria-label="Task preview"
  onpointerenter={handlePreviewPointerEnter}
  onpointerleave={(event) => void handlePreviewPointerLeave(event)}
>
  <MeltActionButton
    class={previewSurfaceClass}
    ariaDisabled={!preview}
    ariaLabel={preview ? `Activate ${preview.title || preview.processName}` : 'Task preview unavailable'}
    onClick={() => void handlePreviewActivate()}
    onKeyDown={(event) => void handlePreviewKeydown(event)}
  >
  {#if preview}
    <div class="preview-header" aria-hidden="true">
      {#if previewIconUrl && previewIconUrl !== failedIconUrl}
        {#key previewIconUrl}
          <img
            class="preview-app-icon"
            src={previewIconUrl}
            alt=""
            width="18"
            height="18"
            draggable="false"
            onerror={(event) => { failedIconUrl = event.currentTarget.getAttribute('src') ?? ''; }}
          />
        {/key}
      {/if}
      <div class="preview-copy">
        <div class="preview-title">{previewPrimaryTitle}</div>
        {#if previewSecondaryText}
          <div class="preview-process">{previewSecondaryText}</div>
        {/if}
      </div>
    </div>

    {#if isNativeLivePreview}
      <div class="preview-frame preview-frame-native" aria-hidden="true"></div>
    {:else if preview.imageUrl}
      <div class="preview-frame">
        <img
          class="preview-image"
          src={preview.imageUrl}
          alt={`Preview of ${preview.title || preview.processName}`}
          draggable="false"
        />
      </div>
    {:else}
      <div class="preview-empty">
        <span>{preview.error ?? 'Preview unavailable'}</span>
      </div>
    {/if}
  {/if}
  </MeltActionButton>

  {#if preview}
    <IconButton
      class="preview-close-button"
      variant="secondary"
      label="Close previewed window"
      icon="close"
      onclick={(event) => void handlePreviewClose(event)}
    />
  {/if}
</div>
