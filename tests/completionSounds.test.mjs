import assert from 'node:assert/strict';
import { existsSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import {
  DEFAULT_QUICK_COMMAND_COMPLETION_SOUND,
  QUICK_COMMAND_COMPLETION_SOUNDS,
  QUICK_COMMAND_COMPLETION_SOUND_OPTIONS,
  coerceQuickCommandsSettings,
  defaultQuickCommandsSettings
} from '../dist-tests/lib/quickCommands.js';
import { defaultShellSettings } from '../dist-tests/lib/settings.js';

const TAURI_DIR = join(fileURLToPath(new URL('../', import.meta.url)), 'src-tauri');
const IDS = ['droplet', 'confirmation-trill', 'quiet-tick', 'kalimba-pluck', 'marimba-fifth', 'warm-fm-bell', 'settle'];
const LABELS = ['Droplet', 'Confirmation Trill', 'Quiet Tick', 'Kalimba Pluck', 'Marimba Fifth', 'Warm FM Bell', 'Settle'];
const conf = JSON.parse(readFileSync(join(TAURI_DIR, 'tauri.conf.json'), 'utf8'));

test('tauri bundle ships exactly the seven completion sounds', () => {
  assert.deepEqual(conf.bundle.resources, IDS.map((id) => `resources/completion-sounds/${id}.wav`));
});

for (const id of IDS) {
  test(`completion sound ${id}.wav is RIFF/WAVE PCM 16-bit and at most one second`, () => {
    const path = join(TAURI_DIR, 'resources', 'completion-sounds', `${id}.wav`);
    assert.ok(existsSync(path), `${id}.wav exists`);
    const wav = readFileSync(path);
    assert.equal(wav.toString('ascii', 0, 4), 'RIFF');
    assert.equal(wav.toString('ascii', 8, 12), 'WAVE');
    let offset = 12, fmt = null, dataBytes = null;
    while (offset + 8 <= wav.length) {
      const tag = wav.toString('ascii', offset, offset + 4);
      const size = wav.readUInt32LE(offset + 4);
      if (tag === 'fmt ') fmt = { format: wav.readUInt16LE(offset + 8), channels: wav.readUInt16LE(offset + 10), rate: wav.readUInt32LE(offset + 12), bits: wav.readUInt16LE(offset + 22) };
      if (tag === 'data') { dataBytes = size; break; }
      offset += 8 + size + (size % 2);
    }
    assert.ok(fmt, 'fmt chunk');
    assert.equal(fmt.format, 1, 'PCM');
    assert.equal(fmt.bits, 16);
    assert.ok(dataBytes > 0, 'has audio data');
    const seconds = dataBytes / (fmt.rate * fmt.channels * 2);
    assert.ok(seconds <= 1, `${id}.wav is ${seconds}s`);
    assert.ok(statSync(path).size < 400 * 1024);
  });
}

test('legacy single chime file is removed', () => {
  assert.ok(!existsSync(join(TAURI_DIR, 'resources', 'quick-command-complete.wav')));
});

test('model exposes the seven sounds with labels in order; default is droplet', () => {
  assert.deepEqual([...QUICK_COMMAND_COMPLETION_SOUNDS], IDS);
  assert.deepEqual(QUICK_COMMAND_COMPLETION_SOUND_OPTIONS.map((option) => option.value), IDS);
  assert.deepEqual(QUICK_COMMAND_COMPLETION_SOUND_OPTIONS.map((option) => option.label), LABELS);
  assert.equal(DEFAULT_QUICK_COMMAND_COMPLETION_SOUND, 'droplet');
  assert.equal(defaultQuickCommandsSettings().completionSound, 'droplet');
  assert.equal(defaultShellSettings().quickCommands.completionSound, 'droplet');
});

test('coerce keeps every valid id and maps unknown, missing or malformed values to droplet', () => {
  for (const id of IDS) assert.equal(coerceQuickCommandsSettings({ completionSound: id }).completionSound, id);
  for (const bad of ['', 'Droplet', 'nope', '../x', 42, null, true, [], {}, undefined]) {
    assert.equal(coerceQuickCommandsSettings({ completionSound: bad }).completionSound, 'droplet', String(bad));
  }
  assert.equal(coerceQuickCommandsSettings({}).completionSound, 'droplet');
  assert.equal(coerceQuickCommandsSettings(undefined).completionSound, 'droplet');
});
