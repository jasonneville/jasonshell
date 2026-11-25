import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { normalizeRust } from './support/repoSource.mjs';

const rustContracts = readFileSync(new URL('../src-tauri/src/contracts.rs', import.meta.url), 'utf8');
const tsCommands = readFileSync(new URL('../src/ipc/commands.ts', import.meta.url), 'utf8');
const tsEvents = readFileSync(new URL('../src/ipc/events.ts', import.meta.url), 'utf8');
const tauriConfig = JSON.parse(readFileSync(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8'));
const mainSource = readFileSync(new URL('../src-tauri/src/main.rs', import.meta.url), 'utf8');
const shellWindows = readFileSync(new URL('../src-tauri/src/shell_windows.rs', import.meta.url), 'utf8');
const surfaces = readFileSync(new URL('../src/ipc/surfaces.ts', import.meta.url), 'utf8');
const surfaceLoader = readFileSync(new URL('../src/lib/surfaceLoader.ts', import.meta.url), 'utf8');
const speechApi = readFileSync(new URL('../src/lib/speech.ts', import.meta.url), 'utf8');
const rustSpeech = readFileSync(new URL('../src-tauri/src/speech.rs', import.meta.url), 'utf8');

test('speech command and event names match Rust and TypeScript contracts', () => {
  for (const command of [
    'start_speech_capture',
    'stop_speech_capture',
    'copy_speech_history_transcript'
  ]) {
    assert.match(rustContracts, new RegExp(`"${command}"`));
    assert.match(tsCommands, new RegExp(`'${command}'`));
  }
  // Status and history are `speech-status` / `speech-history` state-feed topics: their pulls and the status event are retired.
  assert.doesNotMatch([rustContracts.split('#[cfg(test)]')[0], tsCommands, tsEvents].join('\n'), /get_speech_history|get_speech_status|speech:status-changed/);
  assert.match(speechApi, /export function copySpeechHistoryTranscript/);
  assert.match(speechApi, /IPC_COMMANDS\.copySpeechHistoryTranscript/);
});

test('speech history panel native and frontend contracts align', () => {
  for (const command of ['show_speech_history_panel', 'hide_speech_history_panel']) {
    assert.match(rustContracts, new RegExp(`"${command}"`));
    assert.match(tsCommands, new RegExp(`'${command}'`));
  }
  for (const event of ['speech-history-panel:open', 'speech-history-panel:closed']) {
    assert.match(rustContracts, new RegExp(`"${event}"`));
    assert.match(tsEvents, new RegExp(`'${event}'`));
  }
  assert.match(shellWindows, /SPEECH_HISTORY_PANEL_LABEL: &str = "speech-history-panel"/);
  assert.match(surfaces, /speechHistoryPanel: 'speech-history-panel'/);
  assert.match(surfaceLoader, /'speech-history-panel': \(\) => import\('\.\.\/components\/SpeechHistoryPanelSurface\.svelte'\)/);
  assert.match(mainSource, /speech_history_panel::show_speech_history_panel/);
  assert.match(mainSource, /speech_history_panel::hide_speech_history_panel/);
});

test('speech commands and managed runtime are registered in Tauri main', () => {
  assert.match(normalizeRust(mainSource), /\.manage\(speech_runtime::SpeechRuntimeState::default\(\)\)/);
  assert.match(normalizeRust(mainSource), /speech_runtime::start_speech_capture/);
  assert.match(normalizeRust(mainSource), /speech_runtime::copy_speech_history_transcript/);
  assert.match(normalizeRust(mainSource), /speech_runtime::stop_speech_capture/);
  const exit = readFileSync(new URL('../src-tauri/src/graceful_exit.rs', import.meta.url), 'utf8');
  const runtime = readFileSync(new URL('../src-tauri/src/speech_runtime.rs', import.meta.url), 'utf8');
  assert.match(normalizeRust(exit), /crate::speech_runtime::stop_and_drain_speech\(app\)/);
  const drain = runtime.slice(runtime.indexOf('pub(crate) fn stop_and_drain_speech('), runtime.indexOf('\n#[cfg(test)]', runtime.indexOf('pub(crate) fn stop_and_drain_speech(')));
  assert.match(normalizeRust(drain), /shutting_down\.store\(true, Ordering::Release\)[\s\S]*focus\.closed = true;[\s\S]*if focus\.in_flight != 0 \{ return Err\(/);
  assert.match(normalizeRust(drain), /capture\.intake\.first_close\(InputCloseReason::Shutdown\)[\s\S]*state\.workers\.spawn\(move \|\| drop\(capture\)\)\?;[\s\S]*state\.workers\.drain\(\)\?;[\s\S]*DrainReceipt \{ finished: true \}/);
});

test('model-free fresh builds do not require ignored speech binaries as bundle resources', () => {
  const resources = tauriConfig.bundle?.resources ?? [];
  assert.doesNotMatch(JSON.stringify(resources), /speech-models|parakeet/);
});

test('speech cap finalization reason remains optional and cap-only', () => {
  assert.match(tsEvents, /finalizationReason\?: 'recording_cap'/);
  assert.match(rustSpeech, /FinalizationReason/);
  assert.match(rustSpeech, /RecordingCap/);
  assert.match(rustSpeech, /#\[serde\(skip_serializing_if = "Option::is_none"\)\][\s\S]*finalization_reason/);
  assert.doesNotMatch(tsEvents, /finalizationReason\?:\s*'user_finish'/);
});

test('planned speech fallback keeps current IPC names and does not expose streaming claims', () => {
  assert.match(tsCommands, /startSpeechCapture: 'start_speech_capture'/);
  assert.match(tsCommands, /stopSpeechCapture: 'stop_speech_capture'/);
  assert.doesNotMatch(tsEvents, /speechStatusChanged/);
  assert.match(tsEvents, /nonce: SpeechSessionNonce \| null/);
  assert.doesNotMatch(speechApi, /true stateful streaming|stateful streaming/i);
});
