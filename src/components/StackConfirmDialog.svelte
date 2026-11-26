<script lang="ts">
  import { onMount, tick, type Snippet } from 'svelte';
  import { Button } from '../ui';

  type Props = {
    title: string;
    message?: string;
    confirmLabel?: string;
    cancelLabel?: string;
    tone?: 'default' | 'danger';
    busy?: boolean;
    initialFocus?: 'cancel' | 'confirm';
    dismissOnBackdrop?: boolean;
    dismissOnEscape?: boolean;
    onConfirm: () => void;
    onCancel: () => void;
    returnFocus?: HTMLElement | null;
    children?: Snippet;
  };

  let {
    title,
    message = '',
    confirmLabel = 'Confirm',
    cancelLabel = 'Cancel',
    tone = 'default',
    busy = false,
    initialFocus = 'cancel',
    dismissOnBackdrop = true,
    dismissOnEscape = true,
    onConfirm,
    onCancel,
    returnFocus = null,
    children
  }: Props = $props();

  const id = `stack-confirm-${Math.random().toString(36).slice(2)}`;
  let dialog = $state<HTMLDivElement>();
  let cancelButton = $state<HTMLButtonElement | null>(null);
  let confirmButton = $state<HTMLButtonElement | null>(null);

  onMount(() => {
    const origin = returnFocus ?? (document.activeElement instanceof HTMLElement ? document.activeElement : null);
    void tick().then(() => (initialFocus === 'confirm' ? confirmButton : cancelButton)?.focus());
    return () => void tick().then(() => origin?.isConnected && origin.focus());
  });

  function cancel() {
    if (!busy) onCancel();
  }

  export function handleMouseNavigation(direction: -1 | 1): 'consumed' | 'unhandled' {
    if (direction === -1) cancel();
    return 'consumed';
  }

  function handlePointerdown(event: PointerEvent) {
    if (event.pointerType !== 'mouse' || (event.button !== 3 && event.button !== 4)) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    handleMouseNavigation(event.button === 3 ? -1 : 1);
  }

  function focusableDescendants() {
    const candidates = dialog!.querySelectorAll<HTMLElement>([
      'a[href]',
      'area[href]',
      'button',
      'input:not([type="hidden"])',
      'select',
      'textarea',
      'iframe',
      'object',
      'embed',
      'summary',
      'audio[controls]',
      'video[controls]',
      '[contenteditable]:not([contenteditable="false"])',
      '[tabindex]'
    ].join(','));

    return Array.from(candidates).filter((element) => {
      const control = element as HTMLElement & { disabled?: boolean };
      if (control.disabled || element.matches(':disabled') || element.tabIndex < 0) return false;
      const style = getComputedStyle(element);
      return style.display !== 'none' && style.visibility !== 'hidden' && element.getClientRects().length > 0;
    });
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape' && dismissOnEscape && !busy) {
      event.preventDefault();
      event.stopPropagation();
      onCancel();
      return;
    }
    if (event.key === 'ArrowRight') {
      event.preventDefault();
      if (confirmButton && !confirmButton.disabled) confirmButton.focus();
      return;
    }
    if (event.key === 'ArrowLeft') {
      event.preventDefault();
      if (cancelButton && !cancelButton.disabled) cancelButton.focus();
      return;
    }
    if (event.key !== 'Tab') return;
    const focusables = focusableDescendants();
    if (!focusables.length) {
      event.preventDefault();
      dialog!.focus();
      return;
    }
    const index = focusables.indexOf(document.activeElement as HTMLElement);
    const next = event.shiftKey
      ? (index <= 0 ? focusables.length - 1 : index - 1)
      : (index < 0 || index === focusables.length - 1 ? 0 : index + 1);
    event.preventDefault();
    focusables[next]?.focus();
  }
</script>

<div class="stack-confirm-backdrop" role="presentation" onpointerdowncapture={handlePointerdown}>
  <button class="stack-confirm-hitbox" type="button" aria-label="Dismiss confirmation dialog" disabled={busy || !dismissOnBackdrop} onclick={cancel}></button>
  <div bind:this={dialog} class="stack-confirm-dialog" role="alertdialog" aria-modal="true" tabindex="-1" aria-labelledby={`${id}-title`} aria-describedby={`${id}-message`} aria-busy={busy} onkeydown={handleKeydown}>
    <header><span aria-hidden="true"></span><h2 id={`${id}-title`}>{title}</h2></header>
    {#if message}<p id={`${id}-message`}>{message}</p>{:else}<div id={`${id}-message`}>{@render children?.()}</div>{/if}
    {#if message}{@render children?.()}{/if}
    <div class="stack-confirm-actions">
      <Button bind:element={cancelButton} size="lg" disabled={busy} onclick={cancel}>{cancelLabel}</Button>
      <Button bind:element={confirmButton} size="lg" variant={tone === 'danger' ? 'danger' : 'primary'} class={tone === 'danger' ? 'danger' : undefined} disabled={busy} onclick={onConfirm}>{confirmLabel}</Button>
    </div>
  </div>
</div>

<style>
  .stack-confirm-backdrop { background: color-mix(in srgb, var(--js-color-bg) 66%, transparent); display: grid; inset: 0; padding: var(--js-space-3); place-items: center; position: fixed; z-index: var(--js-z-menu); }
  .stack-confirm-hitbox { background: transparent; border: 0; inset: 0; position: absolute; }
  .stack-confirm-dialog { background: color-mix(in srgb, var(--js-color-surface-raised) 95%, var(--js-color-bg)); border: 1px solid color-mix(in srgb, var(--js-color-border) 72%, var(--js-color-accent-border)); border-radius: var(--js-radius-md); animation: stack-confirm-in var(--js-duration-spring-settle) var(--js-ease-spring-settle); box-shadow: var(--js-elevation-3); color: var(--js-color-text); display: grid; gap: var(--js-space-3); max-height: calc(100vh - 24px); max-width: min(30rem, calc(100vw - 24px)); overflow: auto; padding: var(--js-space-4); position: relative; width: 100%; z-index: 1; }
  header { align-items: center; display: grid; gap: var(--js-space-2); grid-template-columns: 4px 1fr; }
  header span { align-self: stretch; background: var(--js-color-accent); border-radius: var(--js-radius-full); box-shadow: 0 0 16px color-mix(in srgb, var(--js-color-accent) 45%, transparent); }
  h2, p { margin: 0; } h2 { color: var(--js-color-text-strong); font: var(--js-type-subtitle); } p { color: var(--js-color-text-muted); font: var(--js-type-body); overflow-wrap: anywhere; user-select: text; }
  .stack-confirm-actions { display: flex; gap: var(--js-space-2); justify-content: flex-end; }
  @keyframes stack-confirm-in { from { opacity: 0; transform: translateY(var(--js-space-1)) scale(0.98); } }
</style>
