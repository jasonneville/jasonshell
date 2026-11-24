<script lang="ts">
  import type { QuickCommandRunHistoryEntry } from '../../lib/quickCommands';
  import type { CommandHistoryController } from './commandHistoryController.svelte';
  import { transcriptLineClass } from './transcript';

  let { run, history }: { run: QuickCommandRunHistoryEntry; history: CommandHistoryController } = $props();

  type Line = QuickCommandRunHistoryEntry['transcript'][number];
  const fallbackKey = (line: Line) => `${line.kind}:${line.requestId ?? line.body}:${line.atEpochMs ?? ''}`;
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_static_element_interactions, a11y_no_noninteractive_element_interactions -->
<div class="command-transcript-shell" role="region" tabindex="0" aria-label="Merged transcript" onwheelcapture={history.handleTranscriptFontZoomWheel} onkeydown={history.handleTranscriptKeydown} oncontextmenu={history.handleTranscriptContextMenu}>
  {#if run.transcript.length}
    {#each run.transcript as line (line.sequence ?? fallbackKey(line))}
      <div class={`command-transcript-line ${transcriptLineClass(line.kind)} ${line.secret ? 'secret' : ''} ${line.redacted ? 'redacted' : ''}`} data-kind={line.kind}>{#each history.transcriptSegments(run.runId, line.sequence, fallbackKey(line), line.body) as segment, segmentIndex (segmentIndex)}{#if segment.kind === 'url'}<a class={`command-transcript-token command-transcript-token--${segment.kind}`} href={segment.text} rel="noreferrer noopener" onclick={(event) => history.handleTranscriptUrlClick(event, segment.text)} onauxclick={(event) => history.handleTranscriptUrlAuxClick(event, segment.text)} oncontextmenu={(event) => history.handleTranscriptUrlContextMenu(event)}>{segment.text}</a>{:else if segment.kind}<span class={`command-transcript-token command-transcript-token--${segment.kind}`}>{segment.text}</span>{:else}{segment.text}{/if}{/each}</div>
    {/each}
  {:else if run.stdout || run.stderr}
    <pre class="command-transcript-body">{run.stdout}{run.stderr}</pre>
  {:else}
    <p class="command-list-state">Waiting for transcript…</p>
  {/if}
</div>
