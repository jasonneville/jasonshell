<script lang="ts">
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { onMount, tick } from 'svelte';
  import { installBackdropSync, isBackdropSurface } from './lib/backdrop';
  import { shouldSuppressNativeContextMenu } from './lib/contextMenuPolicy';
  import { loadSurfaceComponent, type SurfaceComponent as LoadedSurfaceComponent } from './lib/surfaceLoader';
  import { readSurfaceInstance, reportSurfaceReady } from './lib/surfaceReady';
  import { installShellPreferencesSync } from './lib/shellPreferences';
  import {
    resolveSurfaceFromLabel,
    shellSurfaceMetadata,
    type ShellSurface
  } from './lib/shellSurface';
  import { installShellThemeSync } from './lib/themes';
  import { uiState } from './lib/uiState';
  import { collectLocalMigration } from './lib/uiStateMigration';

  /** Surfaces allowed to seed the Rust-owned UI state from their localStorage. */
  const UI_STATE_WRITERS: readonly string[] = ['top-bar', 'bottom-bar', 'settings-panel'];

  // An unreadable window label must never boot a second taskbar: route to 'unknown' and render nothing.
  function readWindowLabel(): string | null {
    try {
      return getCurrentWindow().label;
    } catch (error) {
      console.error('JasonShell could not read its window label; no surface will be rendered', error);
      return null;
    }
  }

  const label = readWindowLabel();
  const labelUnavailable = label === null;

  const surface: ShellSurface = resolveSurfaceFromLabel(label ?? undefined);
  const metadata = shellSurfaceMetadata[surface];
  let SurfaceComponent = $state.raw<LoadedSurfaceComponent | null>(null);
  let surfaceLoadFailed = $state(false);

  function suppressNativeContextMenu(event: MouseEvent) {
    if (shouldSuppressNativeContextMenu(event)) event.preventDefault();
  }

  onMount(() => {
    // First paint already came from the localStorage cache (main.ts). Follow Rust from here:
    // one native event feeds themes, preferences and the orders; a writer seeds an empty store once.
    const stopUiState = uiState().start(UI_STATE_WRITERS.includes(surface) ? collectLocalMigration : undefined);
    const uninstallThemeSync = installShellThemeSync();
    const uninstallPreferencesSync = installShellPreferencesSync();
    const uninstallBackdropSync = isBackdropSurface(surface) ? installBackdropSync() : null;

    if (surface !== 'unknown') {
      loadSurfaceComponent(surface)
        ?.then(async (module) => {
          SurfaceComponent = module.default;
          // A lazy window (it has an instance id) tells Rust once its surface is mounted and
          // its listeners are live; Rust holds the window hidden and the open event until then.
          const instance = readSurfaceInstance();
          if (instance === null) return;
          await tick();
          await reportSurfaceReady(instance).catch((error) => {
            console.error('JasonShell could not report its surface ready', error);
          });
        })
        .catch((error) => {
          surfaceLoadFailed = true;
          console.error(`JasonShell failed to load surface component for ${surface}`, error);
        });
    }

    return () => {
      uninstallThemeSync();
      uninstallPreferencesSync();
      uninstallBackdropSync?.();
      stopUiState();
    };
  });
</script>

<svelte:head>
  <title>{metadata.title}</title>
</svelte:head>

<svelte:window oncontextmenu={suppressNativeContextMenu} />

{#if SurfaceComponent}
  <SurfaceComponent />
{:else if labelUnavailable}
  <!-- Diagnostic already logged; render nothing rather than guess a surface. -->
{:else if surface === 'unknown' || surfaceLoadFailed}
  <main class="unsupported-surface">
    <div class="panel">
      <strong>{metadata.title}</strong>
      <p>{metadata.subtitle}</p>
    </div>
  </main>
{/if}

<style>
  .unsupported-surface {
    align-items: center;
    background: var(--js-surface);
    color: var(--js-fg);
    display: grid;
    height: 100%;
    justify-items: center;
    margin: 0;
    width: 100%;
  }

  .panel {
    background: var(--js-fill-control);
    border: 1px solid var(--js-stroke);
    border-radius: var(--js-radius-lg);
    padding: var(--js-space-5) var(--js-space-6);
  }

  .panel strong {
    display: block;
    font: var(--js-type-subtitle);
    margin-bottom: var(--js-space-1);
  }

  .panel p {
    color: var(--js-fg-muted);
    margin: 0;
  }
</style>
