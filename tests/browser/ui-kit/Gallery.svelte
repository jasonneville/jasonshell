<script lang="ts">
  import {
    Button, Checkbox, EmptyState, IconButton, InlineStatus, Input, Menu, MenuItem, MenuSeparator, PanelHeader,
    SearchField, Select, Skeleton, Spinner, Switch, Tabs, Textarea, Tooltip, VirtualList
  } from '../../../src/ui';

  const type = ['caption', 'body', 'body-strong', 'subtitle', 'title', 'display'] as const;
  const variants = ['primary', 'secondary', 'ghost', 'danger'] as const;
  const options = [{ value: 'a', label: 'First option' }, { value: 'b', label: 'Second option' }, { value: 'c', label: 'A third option with a long label' }];
  const rows = Array.from({ length: 2000 }, (_, index) => ({ id: index, name: `Row ${index + 1}` }));

  let tab = $state<'one' | 'two' | 'three'>('one');
  let query = $state('gallery');
  let choice = $state('a');
  let checked = $state(true);
  let on = $state(true);
  let menu = $state<{ x: number; y: number }>();
  let picked = $state('nothing yet');
</script>

<main class="gallery">
  <PanelHeader level={1} title="UI kit" subtitle="Every primitive, in the current theme and density" closeLabel="Close gallery" onclose={() => (picked = 'close')}>
    {#snippet actions()}<IconButton label="Refresh" icon="refresh" />{/snippet}
  </PanelHeader>

  <section aria-label="Type ramp">
    {#each type as step (step)}<p style:font={`var(--js-type-${step})`}>{step}: The quick brown fox jumps 0123456789</p>{/each}
    <p class="weights"><span>Regular 400</span><span>Semibold 600</span><span>Bold 700</span><kbd>Ctrl+Space</kbd></p>
  </section>

  <section aria-label="Buttons">
    {#each variants as variant (variant)}
      <div class="row">
        <Button {variant}>{variant}</Button>
        <Button {variant} size="sm">Small</Button>
        <Button {variant} size="lg" icon="save">Large</Button>
        <Button {variant} disabled>Disabled</Button>
        <Button {variant} busy>Working</Button>
        <Button {variant} aria-pressed="true">Pressed</Button>
        <IconButton {variant} label={`${variant} settings`} icon="settings" />
      </div>
    {/each}
  </section>

  <section aria-label="Fields" class="fields">
    <Input label="Name" hint="Shown in the top bar" value="JasonShell" />
    <Input label="Path" mono error="That folder does not exist." value="C:\missing" />
    <Input label="Disabled" value="Read only" disabled />
    <SearchField label="Search gallery" placeholder="Search…" bind:value={query} />
    <Select label="Melt select" {options} bind:value={choice} />
    <Select native label="Native select" {options} bind:value={choice} />
    <Textarea label="Notes" mono value={'line one\nline two'} />
    <div class="row">
      <Checkbox label="Checkbox" bind:checked />
      <Checkbox label="Mixed" indeterminate />
      <Checkbox label="Disabled" disabled />
    </div>
    <div class="row">
      <Switch label="Switch" bind:checked={on} />
      <Switch label="Off" />
      <Switch label="Disabled" checked disabled />
    </div>
  </section>

  <section aria-label="Feedback">
    <div class="row"><Spinner label="Loading small" /><Spinner size="md" label="Loading medium" /><Spinner size="lg" label="Loading large" /></div>
    <Skeleton lines={3} />
    {#each ['neutral', 'loading', 'info', 'success', 'warning', 'error'] as const as tone (tone)}
      <InlineStatus {tone} role="presentation">{tone}: something happened in the shell.</InlineStatus>
    {/each}
    <InlineStatus tone="error" role="presentation">Could not load.{#snippet actions()}<Button size="sm">Retry</Button>{/snippet}</InlineStatus>
    <EmptyState icon="search" title="No matches" description="Try a shorter name or a different folder.">
      {#snippet actions()}<Button>Clear search</Button>{/snippet}
    </EmptyState>
  </section>

  <section aria-label="Navigation">
    <Tabs label="Example tabs" tabs={[{ id: 'one', label: 'One' }, { id: 'two', label: 'Two' }, { id: 'three', label: 'Disabled', disabled: true }]} bind:value={tab} />
    <Tabs label="Vertical tabs" orientation="vertical" tabs={[{ id: 'one', label: 'One' }, { id: 'two', label: 'Two' }, { id: 'three', label: 'Three' }]} bind:value={tab} />
    <div class="row">
      <Button id="open-menu" aria-haspopup="menu" aria-expanded={Boolean(menu)} onclick={(event) => {
        const box = event.currentTarget.getBoundingClientRect();
        menu = { x: box.left, y: box.bottom + 4 };
      }}>Open menu</Button>
      <Tooltip text="A tooltip that adds detail">
        {#snippet trigger(props)}<button {...props} class="plain">Hover for tooltip</button>{/snippet}
      </Tooltip>
      <output>Picked: {picked}</output>
    </div>
    {#if menu}
      <Menu label="Example menu" anchor={menu} onclose={() => (menu = undefined)}>
        <MenuItem icon="preview" shortcut="Enter" onclick={() => (picked = 'Open')}>Open</MenuItem>
        <MenuItem icon="file_copy" shortcut="Ctrl+C" onclick={() => (picked = 'Copy')}>Copy</MenuItem>
        <MenuItem icon="terminal" submenuLabel="Open with">
          Open with
          {#snippet submenu()}
            <MenuItem onclick={() => (picked = 'Notepad')}>Notepad</MenuItem>
            <MenuItem onclick={() => (picked = 'VS Code')}>VS Code</MenuItem>
          {/snippet}
        </MenuItem>
        <MenuItem checked onclick={() => (picked = 'Pinned')}>Pinned</MenuItem>
        <MenuItem disabled>Unavailable</MenuItem>
        <MenuSeparator />
        <MenuItem icon="delete" destructive onclick={() => (picked = 'Delete')}>Delete</MenuItem>
      </Menu>
    {/if}
  </section>

  <section aria-label="Virtual list">
    <VirtualList class="virtual" items={rows} rowHeight={28} key={(item) => item.id} aria-label="Two thousand rows">
      {#snippet row(item)}<span class="virtual-row">{item.name}</span>{/snippet}
    </VirtualList>
  </section>
</main>

<style>
  .gallery { background: var(--js-surface-raised); color: var(--js-fg); display: grid; gap: var(--js-space-4); grid-template-columns: repeat(auto-fit, minmax(min(100%, 24rem), 1fr)); height: 100%; overflow: auto; padding: var(--js-space-4); }
  .gallery > :global(.js-panel-header) { grid-column: 1 / -1; }
  section { align-content: start; border: 1px solid var(--js-stroke-soft); border-radius: var(--js-radius-md); display: grid; gap: var(--js-space-2); min-width: 0; padding: var(--js-space-3); }
  p { margin: 0; overflow-wrap: anywhere; }
  .row { align-items: center; display: flex; flex-wrap: wrap; gap: var(--js-space-2); }
  .weights { display: flex; flex-wrap: wrap; gap: var(--js-space-3); }
  .weights span:nth-child(2) { font-weight: var(--js-weight-semibold); }
  .weights span:nth-child(3) { font-weight: var(--js-weight-bold); }
  .plain { min-height: var(--js-control-md); padding: 0 var(--js-space-2); }
  section :global(.virtual) { border: 1px solid var(--js-stroke-soft); height: 220px; }
  .virtual-row { align-items: center; display: flex; height: 100%; padding: 0 var(--js-space-2); }
</style>
