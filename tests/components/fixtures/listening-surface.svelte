<script lang="ts">
  // Test-owned stand-in for a lazy surface: registers two open listeners through src/ipc/subscriptions,
  // exactly like production surfaces do after mount. `data-testid` is not used; the role is the locator.
  import { onMount } from 'svelte';
  import { listenHere } from '../../../src/ipc/subscriptions';

  onMount(() => {
    void listenHere('lazy-fixture:open', () => {});
    void listenHere('lazy-fixture:closed', () => {});
  });
</script>
<section role="region" aria-label="Lazy surface fixture">mounted</section>
