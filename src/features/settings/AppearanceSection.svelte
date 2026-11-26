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

<section class="settings-section" aria-labelledby="appearance-heading">
  <h2 id="appearance-heading">Appearance</h2>
  <ThemeEditor bind:this={themeEditor} />

  <Select
    label="Font"
    value={shell.preferences.fontId}
    options={shell.fontSelectOptions}
    onchange={shell.handleFontChange}
  />

  <Select
    label="Stack text editor font"
    value={shell.preferences.stackEditorFontId}
    options={stackEditorFontSelectOptions}
    onchange={shell.handleStackEditorFontChange}
  />

  <div class="google-font-installer">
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

  <Select native
    label="Panel backdrop"
    value={shell.preferences.backdrop}
    options={BACKDROP_OPTIONS}
    onchange={(value) => { if (isBackdropPreference(value)) shell.updatePreferences({ backdrop: value }); }}
  />
  {#if backdrop.message}
    <p class="settings-help" role="status" aria-label="Panel backdrop status">{backdrop.message}</p>
  {/if}

  <div class="settings-toggle-grid">
    <Switch semantics="toggle"
      checked={shell.preferences.compactDensity}
      label="Compact density"
      onchange={(compactDensity) => shell.updatePreferences({ compactDensity })}
    />
    <Switch semantics="toggle"
      checked={shell.preferences.strongFocusRing}
      label="Strong focus rings"
      onchange={(strongFocusRing) => shell.updatePreferences({ strongFocusRing })}
    />
    <Switch semantics="toggle"
      checked={shell.preferences.reducedTransparency}
      label="Reduce transparency"
      onchange={(reducedTransparency) => shell.updatePreferences({ reducedTransparency })}
    />
    <Switch semantics="toggle"
      checked={shell.preferences.showSearchShortcutHint}
      label="Search shortcut hint"
      onchange={(showSearchShortcutHint) => shell.updatePreferences({ showSearchShortcutHint })}
    />
    <Switch semantics="toggle"
      checked={shell.preferences.terminalScreenReaderMode}
      label="Terminal screen reader support"
      onchange={(terminalScreenReaderMode) => shell.updatePreferences({ terminalScreenReaderMode })}
    />
  </div>
</section>
