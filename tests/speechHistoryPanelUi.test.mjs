import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { control } from './support/svelteControls.mjs';

const mic = readFileSync(new URL('../src/components/TopBarMicControl.svelte', import.meta.url), 'utf8');
const panel = readFileSync(new URL('../src/components/SpeechHistoryPanelSurface.svelte', import.meta.url), 'utf8');
const loader = readFileSync(new URL('../src/lib/surfaceLoader.ts', import.meta.url), 'utf8');
const css = readFileSync(new URL('../src/components/SpeechHistoryPanelSurface.css', import.meta.url), 'utf8');

test('mic keeps primary capture action and opens history from context-menu equivalents', () => {
  assert.match(mic, /onClick=\{\(\) => \{ void toggleSpeech\(\); \}\}/);
  assert.match(mic, /function toggleSpeech[\s\S]*startSpeechCapture\([\s\S]*stopSpeechCapture\(/);
  assert.match(mic, /ariaHaspopup="dialog"/);
  assert.match(mic, /onContextMenu=\{openSpeechHistory\}/);
  assert.match(mic, /onKeyDown=\{handleSpeechHistoryKeydown\}/);
  assert.match(mic, /event\.key === 'ContextMenu'/);
  assert.match(mic, /event\.shiftKey && event\.key === 'F10'/);
  assert.match(mic, /showSpeechHistoryPanel\(\{\s*anchorLeft: rect\.left,\s*anchorWidth: rect\.width\s*\}\)/);
});

test('copy settlement is row-scoped and stale-safe across close or reload', () => {
  assert.match(panel, /copyingNonce = entry\.nonce/);
  assert.match(panel, /copyingNonce === entry\.nonce/);
  assert.match(css, /\.speech-history-row-main/);
  assert.match(css, /\.speech-history-content[\s\S]*-webkit-user-select: text;[\s\S]*user-select: text;/);
  assert.match(css, /\.speech-history-transcript[\s\S]*-webkit-user-select: text;[\s\S]*user-select: text;/);
  assert.match(css, /\.speech-history-copy[\s\S]*-webkit-user-select: none;[\s\S]*user-select: none;/);
  assert.doesNotMatch(panel, /on:(?:pointerdown|mousedown)[^=]*=.*preventDefault/);
  assert.match(css, /@media \(forced-colors: active\)[\s\S]*\.speech-history-copy/);
});

test('surface loader imports dedicated speech history UI', () => {
  assert.match(loader, /'speech-history-panel': \(\) => import\('\.\.\/components\/SpeechHistoryPanelSurface\.svelte'\)/);
});
