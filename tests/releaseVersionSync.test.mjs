import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import * as versionLib from '../scripts/release/version.mjs';

// Tier 3 item 5: the release version has ONE value. package.json, Cargo.toml, tauri.conf.json (and the Cargo.lock
// entry that `cargo build --locked` checks) must agree, and a release tag must be `v<that version>`.
const REPO = fileURLToPath(new URL('../', import.meta.url));
const SCRIPT = fileURLToPath(new URL('../scripts/release/version.mjs', import.meta.url));

const FILES = {
  packageJson: 'package.json',
  cargoToml: 'src-tauri/Cargo.toml',
  tauriConf: 'src-tauri/tauri.conf.json',
  cargoLock: 'src-tauri/Cargo.lock',
};

function fixture({ pkg = '1.2.3', cargo = '1.2.3', tauri = '1.2.3', lock = '1.2.3', cargoToml } = {}) {
  const root = mkdtempSync(join(tmpdir(), 'version-sync-'));
  mkdirSync(join(root, 'src-tauri'), { recursive: true });
  writeFileSync(join(root, FILES.packageJson), JSON.stringify({ name: 'x', version: pkg }));
  writeFileSync(join(root, FILES.cargoToml), cargoToml ?? `[package]\nname = "jason-shell"\nversion = "${cargo}"\nedition = "2021"\n\n[dependencies]\nserde = { version = "9.9.9" }\n`);
  writeFileSync(join(root, FILES.tauriConf), JSON.stringify({ productName: 'JasonShell', version: tauri }));
  writeFileSync(join(root, FILES.cargoLock), `version = 4\n\n[[package]]\nname = "other"\nversion = "9.9.9"\n\n[[package]]\nname = "jason-shell"\nversion = "${lock}"\n`);
  return root;
}

const withFixture = (options, body) => {
  const root = fixture(options);
  try {
    return body(root);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
};

test('the repository itself is version-synchronised (package.json == Cargo.toml == tauri.conf.json == Cargo.lock)', () => {
  const result = versionLib.checkVersions(versionLib.readVersions(REPO));
  assert.deepEqual(result.problems, []);
  assert.equal(result.ok, true);
  assert.equal(result.version, JSON.parse(readFileSync(join(REPO, 'package.json'), 'utf8')).version);
});

test('readVersions returns one entry per source file keyed by repo-relative path', () => {
  withFixture({}, (root) => {
    assert.deepEqual(versionLib.readVersions(root), {
      'package.json': '1.2.3', 'src-tauri/Cargo.toml': '1.2.3', 'src-tauri/tauri.conf.json': '1.2.3', 'src-tauri/Cargo.lock': '1.2.3',
    });
  });
});

test('each source disagreeing is reported by file name', () => {
  for (const [option, file] of [['pkg', 'package.json'], ['cargo', 'src-tauri/Cargo.toml'], ['tauri', 'src-tauri/tauri.conf.json'], ['lock', 'src-tauri/Cargo.lock']]) {
    withFixture({ [option]: '1.2.4' }, (root) => {
      const result = versionLib.checkVersions(versionLib.readVersions(root));
      assert.equal(result.ok, false, option);
      assert.ok(result.problems.some((problem) => problem.includes(file)), `${option}: names ${file}`);
    });
  }
});

test('Cargo.toml parsing reads [package].version only, not dependency versions', () => {
  const cargoToml = '[dependencies]\nserde = { version = "9.9.9" }\n\n[package]\nname = "jason-shell"\nversion = "1.2.3"\n\n[dev-dependencies]\nx = { version = "8.8.8" }\n';
  assert.equal(versionLib.parseCargoPackageVersion(cargoToml), '1.2.3');
});

test('Cargo.toml with an inherited or missing version is a problem, not a guess', () => {
  assert.equal(versionLib.parseCargoPackageVersion('[package]\nname = "x"\nversion.workspace = true\n'), null);
  assert.equal(versionLib.parseCargoPackageVersion('[package]\nname = "x"\n'), null);
  withFixture({ cargoToml: '[package]\nname = "jason-shell"\nversion.workspace = true\n' }, (root) => {
    const result = versionLib.checkVersions(versionLib.readVersions(root));
    assert.equal(result.ok, false);
    assert.ok(result.problems.some((problem) => problem.includes('src-tauri/Cargo.toml')));
  });
});

test('Cargo.lock lookup picks the jason-shell package, not another crate', () => {
  const lock = 'version = 4\n\n[[package]]\nname = "jason-shell-helper"\nversion = "7.7.7"\n\n[[package]]\nname = "jason-shell"\nversion = "1.2.3"\n';
  assert.equal(versionLib.parseCargoLockVersion(lock, 'jason-shell'), '1.2.3');
  assert.equal(versionLib.parseCargoLockVersion(lock, 'absent'), null);
});

test('versions must be strict semver without build metadata', () => {
  for (const bad of ['1.2', '1.2.3.4', 'v1.2.3', '01.2.3', '1.2.3+build5', '', ' 1.2.3', '1.2.x']) {
    withFixture({ pkg: bad, cargo: bad, tauri: bad, lock: bad }, (root) => {
      const result = versionLib.checkVersions(versionLib.readVersions(root));
      assert.equal(result.ok, false, JSON.stringify(bad));
    });
  }
  for (const good of ['0.1.0', '1.2.3', '10.20.30', '1.0.0-beta.1', '2.0.0-rc.1']) {
    withFixture({ pkg: good, cargo: good, tauri: good, lock: good }, (root) => {
      assert.equal(versionLib.checkVersions(versionLib.readVersions(root)).ok, true, good);
    });
  }
});

test('a release tag must be v<version>', () => {
  withFixture({}, (root) => {
    const versions = versionLib.readVersions(root);
    assert.equal(versionLib.checkVersions(versions, { tag: 'v1.2.3' }).ok, true);
    for (const tag of ['1.2.3', 'v1.2.4', 'v1.2', 'release-1.2.3', 'V1.2.3', 'v1.2.3-rc.1']) {
      const result = versionLib.checkVersions(versions, { tag });
      assert.equal(result.ok, false, tag);
      assert.ok(result.problems.some((problem) => problem.includes('tag')), tag);
    }
  });
});

test('expectedTag formats v<version>', () => {
  assert.equal(versionLib.expectedTag('0.1.0'), 'v0.1.0');
});

const run = (args) => spawnSync(process.execPath, [SCRIPT, ...args], { encoding: 'utf8' });

test('cli: exits 0 on the repository and 1 on a mismatched fixture, naming the file', () => {
  const ok = run(['--root', REPO]);
  assert.equal(ok.status, 0, ok.stderr + ok.stdout);
  withFixture({ tauri: '9.9.9' }, (root) => {
    const bad = run(['--root', root]);
    assert.equal(bad.status, 1);
    assert.ok((bad.stdout + bad.stderr).includes('src-tauri/tauri.conf.json'));
  });
});

test('cli: --tag is checked against the single version', () => {
  withFixture({}, (root) => {
    assert.equal(run(['--root', root, '--tag', 'v1.2.3']).status, 0);
    assert.equal(run(['--root', root, '--tag', 'v1.2.4']).status, 1);
  });
});

test('cli: unknown flags are a usage error (exit 2)', () => {
  assert.equal(run(['--frobnicate']).status, 2);
});

test('package.json exposes the version check as a script', () => {
  const scripts = JSON.parse(readFileSync(join(REPO, 'package.json'), 'utf8')).scripts;
  assert.equal(scripts['release:verify-versions'], 'node scripts/release/version.mjs');
});
