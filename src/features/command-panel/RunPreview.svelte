<script lang="ts">
  import type { QuickCommandRunPreview } from '../../lib/quickCommandInputs';

  let {
    preview,
    program = '',
    emptyText
  }: {
    /** From `renderRunPreview`: secrets never carry a value here. */
    preview: QuickCommandRunPreview;
    /** Direct mode: the program the arguments are passed to. */
    program?: string;
    /** What an empty text value reads as, by env name (the editor shows the label the form will ask for). */
    emptyText: (envName: string) => string;
  } = $props();
</script>

<!-- "Will run": the environment the process gets, kept apart from the exact command line or argument list. -->
<section class="command-run-preview" aria-label="Will run">
  <p class="command-run-preview-title" aria-hidden="true">Will run</p>
  {#if preview.env.length}
    <div class="command-run-preview-block" data-preview-env>
      <span class="command-run-preview-tag" aria-hidden="true">env</span>
      <ul>
        <!-- Index keys: an invalid draft can repeat a name. -->
        {#each preview.env as item, index (index)}
          <li data-env-name={item.name} data-secret={item.secret}>
            {item.name}={#if item.secret}<span class="command-run-preview-mask">••••••</span>{:else if item.value}<span class="command-run-preview-value">{item.value}</span>{:else}<span class="command-run-preview-asked">‹{emptyText(item.name)}›</span>{/if}
          </li>
        {/each}
      </ul>
    </div>
  {/if}
  <div class="command-run-preview-block">
    <span class="command-run-preview-tag" aria-hidden="true">run</span>
    {#if program}<span class="command-run-preview-program">{program}</span>{/if}
    {#if preview.args.length}
      <ol class="command-run-preview-args">
        {#each preview.args as arg, index (index)}<li data-run-arg>{arg}</li>{/each}
      </ol>
    {/if}
    {#if preview.commands.length}
      <ol class="command-run-preview-lines">
        {#each preview.commands as line, index (index)}<li data-run-line>{line}</li>{/each}
      </ol>
    {/if}
  </div>
</section>
