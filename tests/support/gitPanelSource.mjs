import { readdirSync } from 'node:fs';
import { readRepoFile } from './repoSource.mjs';

/** Repo-relative paths of the Git panel's UI sources: the surface, its stylesheet and the `src/features/git` split. */
export function gitPanelSourcePaths() {
  const features = readdirSync(new URL('../../src/features/git/', import.meta.url))
    .filter((name) => /\.(svelte|ts)$/.test(name))
    .sort()
    .map((name) => `src/features/git/${name}`);
  return ['src/components/StackGitPanel.svelte', 'src/components/StackGitPanel.css', ...features];
}

/** Everything the panel renders from, concatenated. Text contracts about "the panel" read this, not one file. */
export function readGitPanelSources() {
  return gitPanelSourcePaths().map((path) => readRepoFile(path)).join('\n');
}

/** The panel's stylesheet alone, for geometry contracts. */
export function readGitPanelCss() {
  return readRepoFile('src/components/StackGitPanel.css');
}
