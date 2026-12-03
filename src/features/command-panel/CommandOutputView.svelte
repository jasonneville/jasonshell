<script lang="ts">
  import { Button, EmptyState } from '../../ui';
  import CommandRunForm from './CommandRunForm.svelte';
  import CommandRunTranscript from './CommandRunTranscript.svelte';
  import type { CommandPanelController } from './commandPanelController.svelte';
  import { historyRunStatus, latestRunFor } from './transcript';

  let { panel }: { panel: CommandPanelController } = $props();
  // svelte-ignore state_referenced_locally
  const { history, runForm } = panel;

  // The selected command's live run, else its latest; the console never needs a row expanded.
  const run = $derived(panel.editor.id && !panel.creatingNew ? latestRunFor(history.allHistory, panel.editor.id) : null);
  const label = $derived(panel.selectedSavedCommand?.label ?? panel.editor.label);
  const formatRunTime = (epochMs: number) => new Date(epochMs).toLocaleString();
  // A finished, failed run of a command with declared inputs offers two ways forward.
  const failure = $derived.by(() => {
    const entry = panel.selectedSavedCommand;
    if (!run || run.running || run.exitCode === null || run.exitCode === 0 || !entry?.inputs?.length) return null;
    const lastError = [...run.transcript].reverse().find((line) => line.kind === 'stderr' && line.body.trim())?.body.trim().split(/\r?\n/u).at(-1) ?? '';
    return { entry, code: run.exitCode, lastError };
  });
</script>

<div id="command-panel-output" class="command-pane command-output" role="tabpanel" aria-labelledby="command-tab-output">
  {#if !panel.editor.id || panel.creatingNew}
    <EmptyState class="command-list-state command-output-empty" title={panel.creatingNew ? 'Save the new command to run it.' : 'Select a command to see its output.'} />
  {:else}
    <div class="command-output-meta">
      <strong>{label}</strong>
      {#if run}
        <span>{historyRunStatus(run)} · {formatRunTime(run.startedAtEpochMs)} · PID {run.processId}</span>
        {#if run.running}<span class="command-history-live">Live</span>{/if}
      {/if}
      {#if panel.selectedSavedCommand?.inputs?.length}
        {@const count = panel.selectedSavedCommand.inputs.length}
        <span class="command-output-inputs-note">Asks for {count} {count === 1 ? 'input' : 'inputs'} before running</span>
      {/if}
    </div>
    {#if run}
      <CommandRunTranscript {run} {history} />
    {:else}
      <EmptyState class="command-list-state command-output-empty" title="No output yet." description="Press Enter on the command or use Run to start it." />
    {/if}
    {#if failure && !runForm.current}
      <div class="command-run-failure" role="alert" data-run-failure>
        <p><strong>Exited {failure.code}</strong>{#if failure.lastError}<span> · {failure.lastError}</span>{/if}</p>
        <div class="command-run-failure-actions">
          <Button size="sm" variant="secondary" disabled={Boolean(history.runningId)} onclick={() => panel.requestRun(failure.entry, 'banner', { useLastSubmitted: true })}><svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 3a5 5 0 1 1-4.9 6h1.55A3.5 3.5 0 1 0 5.5 5.5L7 7H3V3l1.44 1.44A4.98 4.98 0 0 1 8 3Z" /></svg>Run again with new values</Button>
          <Button size="sm" variant="secondary" onclick={panel.editCommandLines}><svg viewBox="0 0 16 16" aria-hidden="true"><path d="M11.2 2.3a1 1 0 0 1 1.4 0l1.1 1.1a1 1 0 0 1 0 1.4L6 12.5 3 13l.5-3 7.7-7.7Z" /></svg>Edit command</Button>
        </div>
      </div>
    {/if}
  {/if}
  {#if runForm.current && panel.editor.id === runForm.current.entry.id}
    <CommandRunForm {panel} />
  {/if}
</div>
