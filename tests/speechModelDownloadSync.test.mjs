// Speech model download: the renderer's advertised size and Settings search stay in sync with the Rust manifest.
// The MANIFEST sum is asserted in src-tauri/tests/speech_model_download.rs (it compiles the real manifest and parses
// the renderer constant); the rendered button label is asserted by tests/components/settings-speech-download.test.ts.
import assert from 'node:assert/strict';
import test from 'node:test';
import { SPEECH_MODEL_DOWNLOAD_BYTES } from '../dist-tests/lib/speech.js';
import { SETTINGS_REGISTRY, searchSettings } from '../dist-tests/features/settings/settingsRegistry.js';

test('the advertised download size rounds to the "~661 MB" shown on the button', () => {
  assert.equal(Number.isSafeInteger(SPEECH_MODEL_DOWNLOAD_BYTES), true);
  assert.equal(`~${Math.round(SPEECH_MODEL_DOWNLOAD_BYTES / 1e6)} MB`, '~661 MB');
});

test('Settings search finds Download speech model', () => {
  const entry = SETTINGS_REGISTRY.find((item) => item.id === 'speech.download-speech-model');
  assert.ok(entry, 'registered');
  assert.equal(entry.page, 'speech');
  assert.equal(entry.label, 'Download speech model');
  for (const query of ['Download speech model', 'download', 'parakeet']) {
    const hits = searchSettings(query);
    assert.ok(hits.some((hit) => JSON.stringify(hit).includes('speech.download-speech-model')), `query "${query}" finds it`);
  }
});
