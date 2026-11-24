<script lang="ts">
  import { stackGitPathParts } from './gitFormat';

  let { path }: { path: string } = $props();
  let parts = $derived(stackGitPathParts(path));
</script>

<span class="stack-git-path">
  <span class="stack-git-path__dir">{parts.directory}</span>
  <span class="stack-git-path__sep">{parts.separator}</span>
  <span class="stack-git-path__name">{parts.name}</span>
</span>
