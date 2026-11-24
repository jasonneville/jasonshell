// `npm run test:native`: single index of the opt-in native/consent-gated lanes (TST-17).
//   npm run test:native                       -> prints the lane table (documentation); runs NOTHING.
//   npm run test:native -- --lane acl --run   -> runs one lane. Needs JASONSHELL_NATIVE_TESTS_CONSENT=I_UNDERSTAND,
//                                               refuses in CI. Each lane sets only its own opt-in flags.
// These lanes create hidden native windows, touch the clipboard or read local model files. Never run them
// against the user's live desktop without explicit consent (AGENTS.md: live Tauri/Windows smoke needs consent).
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { assertConsent } from './lib/liveE2e.mjs';

export const CONSENT = { variable: 'JASONSHELL_NATIVE_TESTS_CONSENT', value: 'I_UNDERSTAND' };
const cargo = (test, ...extra) => ({ command: 'cargo', args: ['test', '--manifest-path', 'src-tauri/Cargo.toml', '--test', test, '--', '--ignored', '--test-threads=1', '--nocapture', ...extra] });

export const LANES = {
  acl: { flags: { JASONSHELL_ACL_NATIVE_TESTS: '1' }, effects: 'Hidden native WebView windows + Tauri IPC ACL probes (isolated profile under %LOCALAPPDATA%\\Temp\\opencode).', ...cargo('shell_acl_native_ipc') },
  'snip-clipboard': { flags: { JASONSHELL_SNIP_CLIPBOARD_TESTS: '1' }, effects: 'Writes and reads the real Windows clipboard.', ...cargo('snipping_clipboard_native') },
  'snip-events': { flags: { JASONSHELL_SNIP_EVENTS_TESTS: '1' }, effects: 'Isolated hidden native WebViews for snip event routing.', ...cargo('snipping_event_routing') },
  'snip-placement': { flags: { JASONSHELL_SNIP_PLACEMENT_TESTS: '1' }, effects: 'Visible but non-activating single-display overlay placement.', ...cargo('snipping_monitor_placement') },
  'snip-png-timing': { flags: {}, effects: 'None (synthetic release encode timing only).', ...cargo('snipping_png_codec') },
  'snip-journey': { flags: { JASONSHELL_SNIP_JOURNEY_TESTS: '1' }, effects: 'Synthetic offscreen Tauri snip journey via the Node harness (spawns the app fixture).', command: process.execPath, args: ['--test', 'tests/snippingNativeJourney.test.mjs'] },
  'snip-escape': { flags: { JASONSHELL_SNIP_OVERLAY_ESCAPE_TESTS: '1' }, effects: 'Synthetic overlay Escape delivery via the Node harness (spawns the app fixture).', command: process.execPath, args: ['--test', 'tests/snippingEscapeOverlayNative.test.mjs'] },
  'speech-model': { flags: {}, effects: 'Loads the 650 MB packaged Parakeet model if present (needs the model resource).', ...cargo('speech_model_load') },
  'eou-artifact': { flags: {}, effects: 'Reads JASONSHELL_EOU_MODEL_DIR / JASONSHELL_EOU_FIXTURE_PCM (owner-approved local artifact required).', ...cargo('eou_artifact_spike') },
};

export function describeLanes() {
  const lines = ['Opt-in native lanes (nothing runs without --lane <name> --run and consent):', ''];
  for (const [name, lane] of Object.entries(LANES)) {
    const flags = Object.entries(lane.flags).map(([key, value]) => `${key}=${value}`).join(' ') || '(none)';
    lines.push(`  ${name.padEnd(15)} flags: ${flags}`, `  ${''.padEnd(15)} effects: ${lane.effects}`);
  }
  lines.push('', `Consent: set ${CONSENT.variable}=${CONSENT.value}. Never in CI. Live shell smoke: npm run test:e2e:live.`);
  return lines.join('\n');
}

export function planLane(name, env = process.env) {
  const lane = LANES[name];
  if (!lane) throw new Error(`Unknown lane "${name}". Known: ${Object.keys(LANES).join(', ')}`);
  try { assertConsent({ ...env, JASONSHELL_LIVE_E2E_CONSENT: 'I_UNDERSTAND', JASONSHELL_LIVE_E2E_REAL_PROFILE: 'I_UNDERSTAND' }); } catch { throw new Error('Native lanes never run in CI.'); }
  if (env[CONSENT.variable] !== CONSENT.value) throw new Error(`Set ${CONSENT.variable}=${CONSENT.value} to run native lane "${name}".`);
  return { command: lane.command, args: lane.args, env: { ...env, ...lane.flags } };
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const argv = process.argv.slice(2);
  const laneIndex = argv.indexOf('--lane');
  if (laneIndex < 0 || !argv.includes('--run')) {
    console.log(describeLanes());
  } else {
    try {
      const plan = planLane(argv[laneIndex + 1]);
      const result = spawnSync(plan.command, plan.args, { stdio: 'inherit', env: plan.env, cwd: fileURLToPath(new URL('../', import.meta.url)) });
      process.exitCode = result.status ?? 1;
    } catch (error) {
      console.error(String(error.message));
      process.exitCode = 2;
    }
  }
}
