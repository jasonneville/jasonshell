<script lang="ts">
  import { Checkbox, Select, Switch, Tabs } from '../../src/ui';

  let on = $state(false);
  let checked = $state(false);
  let tab = $state<'one' | 'two'>('one');
  let choice = $state('a');
</script>

<Switch label="Bound switch" bind:checked={on} />
<Checkbox label="Bound checkbox" bind:checked />
<Tabs label="Bound tabs" tabs={[{ id: 'one', label: 'One' }, { id: 'two', label: 'Two' }]} bind:value={tab} />
<Select native label="Bound select" options={[{ value: 'a', label: 'A' }, { value: 'b', label: 'B' }]} bind:value={choice} />
<output>{on} {checked} {tab} {choice}</output>
