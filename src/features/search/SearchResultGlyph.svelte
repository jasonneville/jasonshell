<script lang="ts">
  import MaterialSymbolIcon from '../../components/icons/MaterialSymbolIcon.svelte';
  import type { SearchPanelResult } from '../../lib/searchPanel';

  /** What stands in for a row without its own icon. */
  let { result }: { result: Pick<SearchPanelResult, 'kind' | 'providerId'> } = $props();
</script>

{#if result.kind === 'clipboard'}
  <MaterialSymbolIcon name="content_paste" />
{:else if result.kind === 'windowAction'}
  <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.4" aria-hidden="true">
    <rect x="1.7" y="2.7" width="12.6" height="10.6" rx="1.6" />
    <rect x="1.7" y="2.7" width="6.3" height="10.6" rx="1.6" fill="currentColor" stroke="none" />
  </svg>
{:else if result.providerId === 'plugins'}
  <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" aria-hidden="true">
    <path d="M6 4.2V3.4a1.7 1.7 0 0 1 3.4 0v.8h3.2v3.2h.8a1.7 1.7 0 0 1 0 3.4h-.8v3H2.8V4.2z" />
  </svg>
{:else}
  {result.kind.slice(0, 1).toUpperCase()}
{/if}
