<script lang="ts">
  import { Button, Input, Select, Switch } from '../../ui';
  import ThemeEditor from '../../components/ThemeEditor.svelte';
  import { STACK_EDITOR_FONT_OPTIONS } from '../../lib/shellPreferences';
  import { BACKDROP_OPTIONS, isBackdropPreference, type BackdropController } from './backdropController.svelte';
  import type { ShellSettingsController } from './shellSettingsController.svelte';

  let { shell, backdrop, themeEditor = $bindable() }: {
    shell: ShellSettingsController;
    backdrop: BackdropController;
    themeEditor?: ReturnType<typeof ThemeEditor>;
  } = $props();

  const stackEditorFontSelectOptions = STACK_EDITOR_FONT_OPTIONS.map((font) => ({ value: font.id, label: font.label }));
</script>

<!-- The page h2 (frame) titles Appearance; the theme studio and two option groups sit beneath it. -->
<div class="appearance-page">
<ThemeEditor bind:this={themeEditor} />

<section class="settings-section appearance-group" aria-labelledby="appearance-fonts-heading">
  <h3 id="appearance-fonts-heading">Fonts</h3>

  <div data-setting-id="appearance.font">
    <Select
      label="Font"
      value={shell.preferences.fontId}
      options={shell.fontSelectOptions}
      onchange={shell.handleFontChange}
    />
  </div>

  <div data-setting-id="appearance.stack-editor-font">
    <Select
      label="Stack text editor font"
      value={shell.preferences.stackEditorFontId}
      options={stackEditorFontSelectOptions}
      onchange={shell.handleStackEditorFontChange}
    />
  </div>

  <div class="google-font-installer" data-setting-id="appearance.install-google-font">
    <Input
      label="Install Google Font"
      type="text"
      value={shell.googleFontLink}
      placeholder="https://fonts.google.com/specimen/Roboto"
      spellcheck="false"
      aria-describedby="google-font-help google-font-status"
      oninput={shell.handleGoogleFontLinkInput}
    />
    <Button onclick={shell.installGoogleFont}>Install font</Button>
  </div>
  <p id="google-font-help" class="settings-help">
    Only https://fonts.google.com specimen or family links are accepted.
  </p>
  {#if shell.googleFontStatus}
    <p id="google-font-status" class="settings-success" role="status">{shell.googleFontStatus}</p>
  {:else if shell.googleFontError}
    <p id="google-font-status" class="settings-error" role="alert">{shell.googleFontError}</p>
  {/if}
</section>

<section class="settings-section appearance-group" aria-labelledby="appearance-display-heading">
  <h3 id="appearance-display-heading">Display</h3>
  <div data-setting-id="appearance.panel-backdrop">
    <Select native
      label="Panel backdrop"
      value={shell.preferences.backdrop}
      options={BACKDROP_OPTIONS}
      onchange={(value) => { if (isBackdropPreference(value)) shell.updatePreferences({ backdrop: value }); }}
    />
  </div>
  {#if backdrop.message}
    <p class="settings-help" role="status" aria-label="Panel backdrop status">{backdrop.message}</p>
  {/if}

  <div class="settings-toggle-grid">
    <Switch semantics="toggle"
      data-setting-id="appearance.compact-density"
      checked={shell.preferences.compactDensity}
      label="Compact density"
      onchange={(compactDensity) => shell.updatePreferences({ compactDensity })}
    />
    <Switch semantics="toggle"
      data-setting-id="appearance.strong-focus-rings"
      checked={shell.preferences.strongFocusRing}
      label="Strong focus rings"
      onchange={(strongFocusRing) => shell.updatePreferences({ strongFocusRing })}
    />
    <Switch semantics="toggle"
      data-setting-id="appearance.reduce-transparency"
      checked={shell.preferences.reducedTransparency}
      label="Reduce transparency"
      onchange={(reducedTransparency) => shell.updatePreferences({ reducedTransparency })}
    />
    <Switch semantics="toggle"
      data-setting-id="appearance.search-shortcut-hint"
      checked={shell.preferences.showSearchShortcutHint}
      label="Search shortcut hint"
      onchange={(showSearchShortcutHint) => shell.updatePreferences({ showSearchShortcutHint })}
    />
    <Switch semantics="toggle"
      data-setting-id="appearance.terminal-screen-reader-support"
      checked={shell.preferences.terminalScreenReaderMode}
      label="Terminal screen reader support"
      onchange={(terminalScreenReaderMode) => shell.updatePreferences({ terminalScreenReaderMode })}
    />
  </div>
</section>
</div>

<style>
  .appearance-page { display: grid; gap: var(--js-space-3); min-width: 0; }
  .appearance-group h3 { color: var(--js-color-text-strong); font: var(--js-type-body-strong); margin: 0; }
</style>
