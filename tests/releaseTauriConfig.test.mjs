import assert from 'node:assert/strict';
import { existsSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

// Tier 3 item 5: structured checks of src-tauri/tauri.conf.json for the NSIS per-user installer. Everything is read
// through JSON.parse / binary headers. Nothing secret or environment specific may be committed here: the updater key,
// endpoints, certificate thumbprint and updater artifacts only arrive through the build-time overlay.
const REPO = fileURLToPath(new URL('../', import.meta.url));
const TAURI_DIR = join(REPO, 'src-tauri');
const conf = JSON.parse(readFileSync(join(TAURI_DIR, 'tauri.conf.json'), 'utf8'));
const bundle = conf.bundle ?? {};
const nsis = bundle.windows?.nsis ?? {};
const inTauriDir = (relative) => join(TAURI_DIR, relative);

test('upgrade identity is frozen: changing any of these breaks upgrade-in-place and uninstall of existing installs', () => {
  assert.equal(conf.identifier, 'com.jnev1.jasonshell');
  assert.equal(conf.productName, 'JasonShell');
  assert.equal(conf.mainBinaryName ?? 'jason-shell', 'jason-shell', 'main binary stays jason-shell.exe (installer process detection and helpers re-enter this image)');
});

test('bundling is active and NSIS-only (no MSI/WiX, no portable targets)', () => {
  assert.equal(bundle.active, true);
  assert.deepEqual(bundle.targets, ['nsis']);
  assert.equal(bundle.windows?.wix, undefined);
});

test('installer is per-user: currentUser mode, no elevation requested by the config', () => {
  assert.equal(nsis.installMode, 'currentUser');
  assert.ok(!['perMachine', 'both'].includes(nsis.installMode));
});

test('WebView2 is installed by the Evergreen bootstrapper in silent mode', () => {
  assert.deepEqual(bundle.windows?.webviewInstallMode, { type: 'downloadBootstrapper', silent: true });
});

test('downgrades are refused by the installer', () => {
  assert.equal(bundle.windows?.allowDowngrades, false);
});

test('nothing secret or environment specific is committed: signing, updater and updater artifacts come from the overlay', () => {
  const windows = bundle.windows ?? {};
  for (const key of ['certificateThumbprint', 'signCommand', 'timestampUrl', 'digestAlgorithm', 'tsp']) {
    assert.equal(windows[key], undefined, `bundle.windows.${key} is overlay-only`);
  }
  assert.notEqual(bundle.createUpdaterArtifacts, true, 'updater artifacts are overlay-only');
  assert.equal(conf.plugins?.updater, undefined, 'plugins.updater (pubkey/endpoints) is overlay-only');
  assert.equal(JSON.stringify(conf).includes('BEGIN'), false, 'no key material');
});

test('metadata shown in Apps & features and the installer is filled in', () => {
  for (const key of ['publisher', 'copyright', 'shortDescription', 'longDescription']) {
    assert.equal(typeof bundle[key], 'string', key);
    assert.ok(bundle[key].trim().length >= 3, key);
  }
  assert.equal(bundle.category, 'Utility');
});

test('icons: an ICO with every Windows size, plus a square PNG; installer icon exists', () => {
  assert.ok(Array.isArray(bundle.icon) && bundle.icon.length > 0);
  for (const icon of bundle.icon) assert.ok(existsSync(inTauriDir(icon)), `${icon} exists`);
  const icoPath = bundle.icon.find((icon) => icon.endsWith('.ico'));
  assert.ok(icoPath, 'an .ico is listed');
  const ico = readFileSync(inTauriDir(icoPath));
  assert.equal(ico.readUInt16LE(0), 0, 'ICO reserved');
  assert.equal(ico.readUInt16LE(2), 1, 'ICO type');
  const count = ico.readUInt16LE(4);
  const sizes = [];
  for (let index = 0; index < count; index += 1) {
    const entry = 6 + index * 16;
    assert.ok(entry + 16 <= ico.length, 'directory within file');
    const size = ico[entry] || 256;
    assert.equal(size, ico[entry + 1] || 256, 'square entries');
    const bytes = ico.readUInt32LE(entry + 8);
    const offset = ico.readUInt32LE(entry + 12);
    assert.ok(offset + bytes <= ico.length, `entry ${size} lies inside the file`);
    sizes.push(size);
  }
  for (const required of [16, 24, 32, 48, 256]) assert.ok(sizes.includes(required), `icon.ico contains ${required}x${required} (has ${sizes.join(',')})`);
  const pngPath = bundle.icon.find((icon) => icon.endsWith('.png'));
  assert.ok(pngPath, 'a .png is listed');
  const png = readFileSync(inTauriDir(pngPath));
  assert.deepEqual([...png.subarray(0, 8)], [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  assert.equal(png.readUInt32BE(16), png.readUInt32BE(20), 'square png');
  assert.ok(png.readUInt32BE(16) >= 256);
  assert.ok(existsSync(inTauriDir(nsis.installerIcon)), 'nsis.installerIcon exists');
  assert.ok(String(nsis.installerIcon).endsWith('.ico'));
});

test('resources are exactly the shipped files; user data (speech models) is never bundled and no helper binaries are expected', () => {
  assert.deepEqual(bundle.resources, [
    'resources/completion-sounds/droplet.wav',
    'resources/completion-sounds/confirmation-trill.wav',
    'resources/completion-sounds/quiet-tick.wav',
    'resources/completion-sounds/kalimba-pluck.wav',
    'resources/completion-sounds/marimba-fifth.wav',
    'resources/completion-sounds/warm-fm-bell.wav',
    'resources/completion-sounds/settle.wav'
  ]);
  assert.ok(!existsSync(inTauriDir('resources/quick-command-complete.wav')), 'the single legacy chime is replaced by completion-sounds/');
  let total = 0;
  for (const resource of bundle.resources) {
    assert.ok(existsSync(inTauriDir(resource)), `${resource} exists`);
    total += statSync(inTauriDir(resource)).size;
    assert.ok(!/\.(onnx|bin|safetensors|gguf)$/i.test(resource) && !/model/i.test(resource), `${resource} must not be model data`);
  }
  assert.ok(total < 5 * 1024 * 1024, 'resources stay small; models are user data');
  assert.equal(bundle.externalBin, undefined, 'the app re-enters its own exe for helpers (--internal-* verbs); no sidecar binaries are installed');
});

test('installer hooks file is configured and exists', () => {
  assert.equal(typeof nsis.installerHooks, 'string');
  assert.ok(nsis.installerHooks.endsWith('.nsh'));
  assert.ok(existsSync(inTauriDir(nsis.installerHooks)), 'hooks file exists relative to src-tauri');
});

test('no custom NSIS template: the stock template plus hooks is the supported surface', () => {
  assert.equal(nsis.template, undefined);
});

test('bundle size knobs: lzma compression for the smallest installer', () => {
  assert.equal(nsis.compression, 'lzma');
});

test('CSP and window list are untouched by release work (no remote script origins)', () => {
  assert.ok(conf.app.security.csp.includes("script-src 'self'"));
  assert.ok(!conf.app.security.csp.includes('unsafe-eval'));
  assert.deepEqual(conf.app.windows, []);
});
