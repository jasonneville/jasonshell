<script lang="ts">
  import { Button } from '../../ui';
  import type { EditorIssue, QuickFix } from './inputsEditor';

  let {
    issues,
    alert = true,
    element = $bindable(null),
    onfocusfield,
    onfix
  }: {
    issues: readonly EditorIssue[];
    /** A save was just refused: announce assertively. Later edits update the list quietly until the next refusal. */
    alert?: boolean;
    element?: HTMLDivElement | null;
    /** A summary link was followed: focus that field. */
    onfocusfield: (fieldId: string) => void;
    onfix: (fix: QuickFix) => void;
  } = $props();

  const heading = $derived(`Fix ${issues.length} ${issues.length === 1 ? 'problem' : 'problems'} to save`);
</script>

<!-- The only alert while problems show; a refused save focuses it, and each link focuses the field it names. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div bind:this={element} class="command-validation-summary" role={alert ? 'alert' : undefined} tabindex="-1" data-validation-summary aria-labelledby={alert ? 'command-validation-summary-title' : undefined}>
  <p id="command-validation-summary-title" class="command-validation-summary-title">{heading}</p>
  <ul>
    {#each issues as issue (issue.key)}
      <li>
        <a href={`#${issue.fieldId}`} onclick={(event) => { event.preventDefault(); onfocusfield(issue.fieldId); }}>{issue.message}</a>
        {#if issue.fixes.length}
          <span class="command-validation-fixes">
            {#each issue.fixes as fix (fix.label)}
              <Button size="sm" variant="secondary" onclick={() => onfix(fix)}>{fix.label}</Button>
            {/each}
          </span>
        {/if}
      </li>
    {/each}
  </ul>
</div>
