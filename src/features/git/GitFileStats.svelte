<script lang="ts">
  import { fileStatLabel } from './gitFormat';

  /** `label` prefixes the accessible name: "Changes +3 -7", "History +1 -0", "Stash +2 -1". */
  let { label, additions, deletions }: { label: string; additions: number; deletions: number } = $props();
</script>

<span class="stack-git-history-file__stats" aria-label={`${label} ${fileStatLabel({ additions, deletions })}`}>
  <span class="stack-git-history-file__stat stack-git-history-file__stat--success">+{additions}</span>
  <span class="stack-git-history-file__stat stack-git-history-file__stat--error">-{deletions}</span>
</span>
