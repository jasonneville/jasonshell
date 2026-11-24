<script lang="ts">
  import { VirtualList } from '../../ui';
  import {
    STACK_GIT_DIFF_ROW_HEIGHT as DIFF_ROW_HEIGHT,
    STACK_GIT_DIFF_VIRTUAL_THRESHOLD as DIFF_VIRTUAL_THRESHOLD,
    type StackGitDiffRow
  } from '../../lib/stackGitPanelState';

  type Props = {
    rows: readonly StackGitDiffRow[];
    gutterWidth: string;
    label: string;
    /** Plain text shown instead of rows (loading / empty placeholders). */
    statusText?: string | null;
  };
  let { rows, gutterWidth, label, statusText = null }: Props = $props();

  const NOTICE_PREFIX = 'Diff truncated after ';

  let virtual = $derived(statusText === null && rows.length > DIFF_VIRTUAL_THRESHOLD);
  // The truncation notice is the final row. A windowed list would keep it off screen, so it is pinned below the list.
  let notice = $derived.by(() => {
    const last = rows.at(-1);
    return virtual && last?.kind === 'meta' && last.text.startsWith(NOTICE_PREFIX) ? last : null;
  });
  let body = $derived(notice ? rows.slice(0, -1) : rows);
  // Monospace: every virtual line is as wide as the longest one, so backgrounds span the horizontal scroll.
  let contentWidth = $derived.by(() => {
    if (!virtual) return 0;
    let widest = 0;
    for (const row of rows) {
      let width = 0;
      for (const char of row.text) width += char === '\t' ? 4 : 1;
      widest = Math.max(widest, width);
    }
    return widest;
  });
</script>

{#snippet line(rendered: StackGitDiffRow)}<span class={`stack-git-diff-line stack-git-diff-line--${rendered.kind}`} data-kind={rendered.kind}><span class="stack-git-diff-line__gutter" aria-hidden="true">{rendered.newLineNumber || rendered.oldLineNumber}</span>{#if rendered.kind === 'meta'}<span class="stack-git-diff-line__meta">{rendered.text}</span>{:else}<span class="stack-git-diff-line__prefix">{rendered.prefix}</span><span class="stack-git-diff-line__body">{rendered.body}</span>{/if}</span>{/snippet}

{#if virtual}
  <div
    class="stack-git-diff-view stack-git-diff-view--virtual"
    role="group"
    aria-label={label}
    style:--stack-git-diff-gutter-width={gutterWidth}
    style:--stack-git-diff-row-height={`${DIFF_ROW_HEIGHT}px`}
    style:--stack-git-diff-content-width={`${contentWidth}ch`}
  >
    <VirtualList
      class="stack-git-diff-virtual"
      items={body}
      rowHeight={DIFF_ROW_HEIGHT}
      key={(_row, index) => index}
      role="presentation"
      overscan={10}
      style={`height: ${body.length * DIFF_ROW_HEIGHT}px`}
    >
      {#snippet row(item)}{@render line(item)}{/snippet}
    </VirtualList>
    {#if notice}{@render line(notice)}{/if}
  </div>
{:else}
  <pre class="stack-git-diff-view" style:--stack-git-diff-gutter-width={gutterWidth} aria-label={label}>{#if statusText !== null}{statusText}{:else}{#each rows as rendered}{@render line(rendered)}{/each}{/if}</pre>
{/if}
