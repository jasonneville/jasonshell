<script lang="ts">
  import { Button } from '../../ui';
  import type { QuickCommandRunHistoryEntry } from '../../lib/quickCommands';
  import type { CommandHistoryController } from './commandHistoryController.svelte';
  import { TRANSCRIPT_INITIAL_ROWS, TRANSCRIPT_ROWS_STEP, transcriptLineClass, transcriptWindow } from './transcript';

  let { run, history }: { run: QuickCommandRunHistoryEntry; history: CommandHistoryController } = $props();

  type Line = QuickCommandRunHistoryEntry['transcript'][number];
  const fallbackKey = (line: Line) => `${line.kind}:${line.requestId ?? line.body}:${line.atEpochMs ?? ''}`;

  // Only the newest rows are in the DOM; the run's own cap (256 rows) bounds how far "Show earlier" can reach.
  // Expansion is keyed by run id so a reused instance never carries it to another run.
  let expansion = $state({ runId: '', rows: TRANSCRIPT_INITIAL_ROWS });
  const visibleRows = $derived(expansion.runId === run.runId ? expansion.rows : TRANSCRIPT_INITIAL_ROWS);
  const windowed = $derived(transcriptWindow(run.transcript, visibleRows));
</script>

{#snippet transcriptLine(line: Line)}
  <div class={`command-transcript-line ${transcriptLineClass(line.kind)} ${line.secret ? 'secret' : ''} ${line.redacted ? 'redacted' : ''}`} data-kind={line.kind}>{#each history.transcriptSegments(run.runId, line.sequence, fallbackKey(line), line.body) as segment, segmentIndex (segmentIndex)}{#if segment.kind === 'url'}<a class={`command-transcript-token command-transcript-token--${segment.kind}`} href={segment.text} rel="noreferrer noopener" onclick={(event) => history.handleTranscriptUrlClick(event, segment.text)} onauxclick={(event) => history.handleTranscriptUrlAuxClick(event, segment.text)} oncontextmenu={(event) => history.handleTranscriptUrlContextMenu(event)}>{segment.text}</a>{:else if segment.kind}<span class={`command-transcript-token command-transcript-token--${segment.kind}`}>{segment.text}</span>{:else}{segment.text}{/if}{/each}</div>
{/snippet}

<!-- The shell is white-space: pre-wrap, so its markup carries no whitespace between nodes (no blank first line). -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_static_element_interactions, a11y_no_noninteractive_element_interactions -->
<div class="command-transcript-shell" role="region" tabindex="0" aria-label="Merged transcript" onwheelcapture={history.handleTranscriptFontZoomWheel} onkeydown={history.handleTranscriptKeydown} oncontextmenu={history.handleTranscriptContextMenu}>{#if run.transcript.length}{#if windowed.pinned}{@render transcriptLine(windowed.pinned)}{/if}{#if windowed.hidden > 0}<Button size="sm" variant="ghost" aria-label={`Show earlier output (${windowed.hidden} hidden rows)`} onclick={() => { expansion = { runId: run.runId, rows: visibleRows + TRANSCRIPT_ROWS_STEP }; }}>Show earlier ({windowed.hidden})</Button>{/if}{#each windowed.rows as line (line.sequence ?? fallbackKey(line))}{@render transcriptLine(line)}{/each}{:else if run.stdout || run.stderr}<pre class="command-transcript-body">{run.stdout}{run.stderr}</pre>{:else}<p class="command-list-state">Waiting for transcript…</p>{/if}</div>
