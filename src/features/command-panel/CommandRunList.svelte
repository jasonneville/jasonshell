<script lang="ts">
  import { EmptyState } from '../../ui';
  import CommandRunTranscript from './CommandRunTranscript.svelte';
  import type { CommandPanelController } from './commandPanelController.svelte';
  import { historyRunKey, historyRunStatus } from './transcript';

  let { panel }: { panel: CommandPanelController } = $props();
  // svelte-ignore state_referenced_locally
  const { history } = panel;

  const formatRunTime = (epochMs: number) => new Date(epochMs).toLocaleString();
</script>

<div id="command-panel-history" class="command-pane" role="tabpanel" aria-labelledby="command-tab-history" aria-busy={history.loading}>
  <div class="command-history-host">
    {#if history.loading && !history.history.length}
      <p class="command-list-state command-history-loading">Loading output…</p>
    {:else if !panel.editor.id}
      <EmptyState class="command-list-state" title="Select a command to view runs." />
    {:else if !history.history.length}
      <EmptyState class="command-list-state" title="No runs yet." />
    {/if}
    <div class="command-history-list">
      {#each history.history as run (historyRunKey(run))}
        {@const label = history.commandLabelFor(run.commandId)}
        {@const status = historyRunStatus(run)}
        <details class="command-history-run" open={run.running || history.isRunExpanded(run)} ontoggle={(event) => history.handleRunToggle(event, run)}>
          <summary class:running={run.running} aria-label={`${label} · ${status}`}>
            <div class="command-history-meta">
              <strong>{label}</strong>
              <span>{status} · {formatRunTime(run.startedAtEpochMs)} · PID {run.processId}</span>
            </div>
            {#if run.running}<span class="command-history-live">Live</span>{/if}
          </summary>
          <div class="command-history-body"><CommandRunTranscript {run} {history} /></div>
        </details>
      {/each}
    </div>
  </div>
</div>
