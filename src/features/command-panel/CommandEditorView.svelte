<script lang="ts">
  import { AssetIcon, Button, IconButton, Input, Select, Textarea } from '../../ui';
  import { QUICK_COMMAND_MODES, type QuickCommandMode } from '../../lib/quickCommands';
  import type { CommandPanelController } from './commandPanelController.svelte';

  let { panel }: { panel: CommandPanelController } = $props();

  const modeLabels: Record<QuickCommandMode, string> = { direct: 'Program', commandBlock: 'Command block' };
  const modeOptions = QUICK_COMMAND_MODES.map((mode) => ({ value: mode, label: modeLabels[mode] }));
  const saveIconUrl = new URL('../../assets/icons/save_24dp_E3E3E3_FILL0_wght400_GRAD0_opsz24.svg', import.meta.url).href;
  const cancelIconUrl = new URL('../../assets/icons/cancel_presentation_24dp_E3E3E3_FILL0_wght400_GRAD0_opsz24.svg', import.meta.url).href;
  const busy = $derived(panel.saving || Boolean(panel.history.runningId));

  const text = (event: Event) => (event.currentTarget as HTMLInputElement | HTMLTextAreaElement).value;
</script>

<div id="command-panel-configuration" class="command-pane" role="tabpanel">
  {#if panel.formErrors.length}
    <ul class="command-form-errors" role="alert">{#each panel.formErrors as error (error)}<li>{error}</li>{/each}</ul>
  {/if}
  <Input label="Label" value={panel.editor.label} maxlength={96} spellcheck="false" oninput={(event) => panel.updateEditor({ label: text(event) })} />
  <Select native label="Mode" value={panel.editor.mode} options={modeOptions} onchange={(mode) => panel.updateEditor({ mode: mode as QuickCommandMode })} />
  {#if panel.editor.mode === 'direct'}
    <Input label="Program" value={panel.editor.targetPath} spellcheck="false" placeholder="git.exe" oninput={(event) => panel.updateEditor({ targetPath: text(event) })} />
  {/if}
  <Input label="Working directory" value={panel.editor.cwd} spellcheck="false" placeholder="Optional absolute path" oninput={(event) => panel.updateEditor({ cwd: text(event) })} />
  <label>
    <span>Artifact location</span>
    <div class="command-artifact-input-shell">
      <Input value={panel.editor.artifactLocation} spellcheck="false" placeholder="Optional absolute Windows path" oninput={(event) => panel.updateEditor({ artifactLocation: text(event) })} />
      <IconButton label="Pick artifact folder" icon="folder" class="command-icon-button command-artifact-picker-button" disabled={panel.artifactPickerBusy} onclick={() => void panel.pickArtifactLocation()} />
    </div>
  </label>
  {#if panel.editor.mode === 'direct'}
    <Textarea mono label="Arguments (one per line)" rows={5} spellcheck="false" value={panel.editor.argsText} oninput={(event) => panel.updateEditor({ argsText: text(event) })} />
  {:else}
    <Textarea mono label="Commands (one per line)" rows={8} spellcheck="false" value={panel.editor.commandsText} placeholder={'cd C:\\dev\\my-app\npython app.py'} oninput={(event) => panel.updateEditor({ commandsText: text(event) })} />
  {/if}
  <div class="command-editor-actions">
    <Button variant="primary" class="command-editor-icon-button" aria-label="Save command" tooltip="Save command" disabled={busy} onclick={() => void panel.saveEntry()}><AssetIcon class="command-save-icon" src={saveIconUrl} />{panel.saving ? 'Saving…' : ''}</Button>
    <IconButton label="Cancel command editing" variant="secondary" class="command-editor-icon-button" disabled={busy} onclick={panel.startNewEntry}><AssetIcon class="command-cancel-icon" src={cancelIconUrl} /></IconButton>
  </div>
</div>
