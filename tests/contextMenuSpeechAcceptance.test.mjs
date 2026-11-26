import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import test from 'node:test';
import { ruleDeclarations } from './support/designTokens.mjs';
import { markupNodes } from './support/svelteControls.mjs';

const source = (path) => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');
const menuPath = 'src/components/ContextMenu.svelte';

test('shared app-owned menu delegates to the kit menu item, which owns icons, disabled and destructive rows', () => {
  assert.ok(existsSync(new URL(`../${menuPath}`, import.meta.url)), 'shared ContextMenu component required');
  const [item] = markupNodes('src/components/ContextMenuItem.svelte');
  assert.equal(item.name, 'MenuItem');
  for (const prop of ['icon', 'disabled', 'destructive', 'aria-label', 'onclick']) assert.ok(prop in item.attrs, prop);
  const menu = ruleDeclarations('src/ui/menu.css', '.js-menu');
  assert.equal(menu['border-radius'], '8px');
  assert.match(menu.animation, /^js-menu-in /);
});

test('app-controlled Stack, terminal, command, and Git menus share menu presentation', () => {
  for (const path of [
    'src/components/StackPopupSurface.svelte',
    'src/components/TerminalPanelSurface.svelte',
    'src/components/CommandPanelSurface.svelte',
    'src/features/git/GitIgnoreFlow.svelte'
  ]) {
    assert.ok(/ContextMenu/.test(source(path)), `${path} should consume the shared menu`);
  }
});

test('taskbar and pin right-click menus are app-owned rather than native popup dispatch', () => {
  for (const path of [
    'src/components/BottomBar.svelte',
    'src/components/TopBar.svelte',
    'src/components/QuickLaunchPanelSurface.svelte',
    'src/components/TaskGallerySurface.svelte'
  ]) {
    const component = source(path);
    assert.ok(/ContextMenu/.test(component), `${path} should render an app-owned menu`);
    assert.ok(!/\b(?:showLauncherContextMenu|showTaskWindowContextMenu|showQuickLaunchPanelContextMenu|showTaskGalleryContextMenu)\s*\(/.test(component), `${path} should not dispatch native popup menus`);
  }
});

test('speech capture retains original typing target and verifies focus before injecting paste', () => {
  const runtime = source('src-tauri/src/speech_runtime.rs');
  assert.ok(/(?:capture|snapshot|record)[\s\S]{0,100}(?:target|foreground|focus)/i.test(runtime), 'capture intended target at start');
  assert.ok(/(?:target|foreground|focus)[\s\S]{0,120}(?:verify|validat|match)/i.test(runtime), 'verify original target before paste');
  assert.ok(/(?:paste|send_input|SendInput)/i.test(runtime), 'inject paste to verified target');
  assert.match(runtime, /speech_clipboard::write_unicode_text,[\s\S]*?speech_clipboard::paste_with_restore\(text,/, 'plain copy and paste-back both publish the transcript');
});

test('speech history copy remains clipboard-only, never paste or injected keystrokes', () => {
  const runtime = source('src-tauri/src/speech_runtime.rs');
  const history = runtime.match(/pub\(crate\) async fn copy_speech_history_transcript\([\s\S]*?\n\}/)?.[0];
  assert.ok(history, 'history copy command present');
  assert.match(history, /write_unicode_text\(transcript\)/);
  assert.doesNotMatch(history, /paste|send_input|SendInput/i);
});
