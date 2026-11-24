<script lang="ts">
  import ContextMenu from '../../components/ContextMenu.svelte';
  import ContextMenuItem from '../../components/ContextMenuItem.svelte';
  import type { TerminalPanelController } from './TerminalPanelController.svelte';
  import type { TerminalActionId } from './terminalActions';
  import { reportTerminalError } from './terminalErrors';

  let { controller, x, y }: { controller: TerminalPanelController; x: number; y: number } = $props();

  const ui = $derived(controller.ui);
  const enabled = (id: TerminalActionId) => controller.actionEnabled(id);
  const run = (id: TerminalActionId) => void controller.runAction(id);
  const closeThen = (action: () => Promise<void>) => {
    ui.contextMenu = null;
    action().catch((error) => reportTerminalError('Terminal context menu action failed', error));
  };
</script>

<ContextMenu className="terminal-panel-context-menu" tabindex={-1} style={`left: ${x}px; top: ${y}px;`} onpointerdown={(event) => event.stopPropagation()}>
  <ContextMenuItem icon="file_copy" disabled={!enabled('copySelection')} onClick={() => closeThen(() => controller.commands.copySelection())}>Copy</ContextMenuItem>
  <ContextMenuItem icon="file_copy" disabled={!enabled('copyCommand')} onClick={() => run('copyCommand')}>Copy command</ContextMenuItem>
  <ContextMenuItem icon="file_copy" disabled={!enabled('copyCommandOutput')} onClick={() => void controller.commands.copySelectedCommandOutput()}>Copy command output</ContextMenuItem>
  <ContextMenuItem icon="refresh" disabled={!enabled('rerunCommand')} onClick={() => run('rerunCommand')}>Rerun command</ContextMenuItem>
  <ContextMenuItem onClick={() => { controller.commands.showQuickSelect(); ui.contextMenu = null; }}>Quick Select target</ContextMenuItem>
  <ContextMenuItem icon="content_paste" onClick={() => closeThen(() => controller.commands.paste())}>Paste</ContextMenuItem>
  <ContextMenuItem icon="folder" disabled={!enabled('openCwdInFiles')} onClick={() => run('openCwdInFiles')}>Reveal cwd in Files</ContextMenuItem>
  <ContextMenuItem icon="terminal" disabled={!enabled('openExternalTerminalHere')} onClick={() => run('openExternalTerminalHere')}>Open external terminal</ContextMenuItem>
  <ContextMenuItem icon="code_blocks" disabled={!enabled('openInVscode')} onClick={() => run('openInVscode')}>Open cwd in VS Code</ContextMenuItem>
</ContextMenu>
