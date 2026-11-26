<script>
  import '../../../src/components/StackGitPanel.css';
  import Tabs from '../../../src/ui/Tabs.svelte';
  export let view = 'states';
  const tabItems = [{ id: 'a', label: 'First' }, { id: 'b', label: 'Second' }];
  const statuses = ['added', 'modified', 'deleted', 'renamed', 'untracked', 'conflict'];
</script>

<!-- Production app.css + StackGitPanel.css only; no Tauri IPC. -->
{#if view === 'badges'}
  <section class="stack-git-panel" style="padding: 16px">
    {#each statuses as status (status)}
      <span id={`badge-${status}`} class={`stack-git-badge git-status-${status}`}>{status[0].toUpperCase()}</span>
    {/each}
  </section>
{:else if view === 'tabs'}
  <main>
    <Tabs label="Fixture tabs" tabs={tabItems} value="b" onchange={() => {}} />
  </main>
{:else}
  <main>
    <div id="selected-row" role="option" aria-selected="true" tabindex="0">Selected row</div>
    <button id="pressed-button" type="button" aria-pressed="true">Pressed</button>
    <button id="current-button" type="button" aria-current="true">Current</button>
    <button id="disabled-button" type="button" disabled>Disabled</button>
    <div id="plain-row" role="option" aria-selected="false" tabindex="-1">Plain row</div>
    <div id="tab-leaf" role="tab" aria-selected="true" tabindex="0">Tab</div>
    <div id="row-leaf" role="row" aria-selected="true" tabindex="0">Row</div>
    <!-- Non-leaf containers carrying a state class must keep their own colors under forced colors. -->
    <div id="active-container" class="active">Plain wrapper text</div>
    <div id="selected-container" class="selected">Plain wrapper text</div>
    <!-- Stack-style selected row with a git badge and muted text inside. -->
    <div id="stack-row" role="row" aria-selected="true" tabindex="0">
      <span id="stack-badge" class="stack-git-badge git-status-modified">M</span>
      <span id="stack-muted" style="color: var(--js-color-text-muted)">muted detail</span>
    </div>
  </main>
{/if}
