// `npm run release:build [-- --dry-run] [--json] [--out <dir>] [--require-signed]`
//
// preflight -> version check -> overlay -> ONE `tauri build --bundles nsis` -> collect installer -> SHA256SUMS ->
// size report -> manifest. Every side effect goes through injectable `deps`, so the dry run (the E2E for this pipeline) can
// prove it only reads versions and prints, and the real run is testable against fakes. Secrets reach the build only through
// the process environment (the Tauri CLI reads `TAURI_SIGNING_PRIVATE_KEY` itself); they are never put on a command line,
// in the overlay, the manifest or any log line. Exit codes: 0 ok, 1 build or artifact failure, 2 usage or invalid input.
import * as fs from 'node:fs';
import { spawnSync } from 'node:child_process';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { buildChecksums, buildManifest, expectedInstallerName, renderManifest, sha256Hex } from './checksums.mjs';
import { BASE_URL_ENV, UpdaterFeedError, buildUpdaterFeed, normalizeBaseUrl, renderUpdaterFeed } from './updaterFeed.mjs';
import { ENV, OverlayError, buildOverlay, describeSummary, renderOverlay, resolveUpdaterConfig } from './overlay.mjs';
import { buildSizeReport, formatBytes, formatSizeReport, parsePeSections } from './sizeReport.mjs';
import { checkVersions, readVersions } from './version.mjs';

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
const PRODUCT_NAME = 'JasonShell';
const OVERLAY_FILE = 'tauri.release.overlay.json';
const BUNDLE_DIR = ['src-tauri', 'target', 'release', 'bundle', 'nsis'];
const EXE_PATH = ['src-tauri', 'target', 'release', 'jason-shell.exe'];

export class UsageError extends Error {
  constructor(message) {
    super(message);
    this.name = 'UsageError';
    this.code = 'usage';
  }
}

export function parseArgs(argv) {
  const options = { dryRun: false, json: false, out: 'dist-release', requireSigned: false };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === '--dry-run') options.dryRun = true;
    else if (arg === '--json') options.json = true;
    else if (arg === '--require-signed') options.requireSigned = true;
    else if (arg === '--out') {
      const value = argv[index + 1];
      if (value === undefined || value.startsWith('--')) throw new UsageError('--out needs a directory');
      options.out = value;
      index += 1;
    } else {
      throw new UsageError(`unknown argument: ${arg}`);
    }
  }
  return options;
}

/** The fixed step list. `tauri-build.command` is the only process the pipeline starts. */
export function planRelease({ out }) {
  return [
    { id: 'preflight', title: 'Validate the environment: overlay inputs and the signing requirement' },
    { id: 'verify-versions', title: 'package.json, Cargo.toml, tauri.conf.json and Cargo.lock agree on one version' },
    { id: 'overlay', title: `Write the build-time config overlay (${join(out, OVERLAY_FILE)})` },
    {
      id: 'tauri-build',
      title: 'Build the frontend, the release executable and the NSIS installer',
      command: ['npm', 'run', 'tauri', '--', 'build', '--bundles', 'nsis', '--config', join(out, OVERLAY_FILE)],
    },
    { id: 'collect-artifacts', title: 'Copy the installer (and its update signature, when generated) into the output directory' },
    { id: 'checksums', title: 'Write latest.json (signed update artifact + https base URL only) and SHA256SUMS.txt covering every published file' },
    { id: 'size-report', title: 'Write size-report.txt (executable sections, executable and installer size)' },
    { id: 'manifest', title: 'Write release-manifest.json' },
  ];
}

class Failure extends Error {
  constructor(exitCode, message) {
    super(message);
    this.exitCode = exitCode;
  }
}

/**
 * Never goes through a shell, so spaces and metacharacters in `--out` or in the checkout path are plain argument bytes.
 * `npm` runs as `node npm-cli.js ...`: from `npm_execpath` (set by `npm run`) or the npm that ships beside this node.
 */
function resolveCommand(command, args, env) {
  if (command !== 'npm') return { file: command, argv: args };
  const bundled = join(dirname(process.execPath), 'node_modules', 'npm', 'bin', 'npm-cli.js');
  const cli = [env.npm_execpath, bundled].find((candidate) => typeof candidate === 'string' && /npm-cli\.js$/.test(candidate) && fs.existsSync(candidate));
  if (!cli) throw new Failure(2, 'npm was not found: run this script as `npm run release:build`');
  return { file: process.execPath, argv: [cli, ...args] };
}

export const defaultDeps = () => ({
  env: process.env,
  root: REPO_ROOT,
  spawn: (command, args, { cwd, env }) => {
    const { file, argv } = resolveCommand(command, args, env);
    const result = spawnSync(file, argv, { cwd, env, stdio: 'inherit', shell: false });
    return { status: result.status ?? 1 };
  },
  capture: (command, args) => {
    const result = spawnSync(command, args, { encoding: 'utf8' });
    return { status: result.status ?? 1, stdout: result.stdout ?? '' };
  },
  mkdir: (path) => fs.mkdirSync(path, { recursive: true }),
  writeFile: (path, data) => fs.writeFileSync(path, data),
  copyFile: (from, to) => fs.copyFileSync(from, to),
  readFile: (path) => fs.readFileSync(path),
  exists: (path) => fs.existsSync(path),
  listDir: (path) => fs.readdirSync(path),
  stat: (path) => fs.statSync(path),
  log: (line) => console.log(line),
  logError: (line) => console.error(line),
});

export async function runRelease(options, deps) {
  const root = deps.root ?? REPO_ROOT;
  const logError = deps.logError ?? deps.log;
  const say = (line) => {
    if (!options.json) deps.log(line);
  };
  const report = { dryRun: options.dryRun, version: null, signed: false, updater: 'disabled', warnings: [], steps: [] };
  const stepStatus = (id, status, detail) => {
    const entry = report.steps.find((step) => step.id === id);
    entry.status = status;
    if (detail !== undefined) entry.detail = detail;
  };
  const displayPlan = planRelease({ out: options.out });
  report.steps = displayPlan.map((step) => ({ ...step, status: 'planned' }));

  try {
    // ---- preflight: input validation never depends on the build and is also checked by the dry run
    let overlayResult;
    try {
      overlayResult = buildOverlay(deps.env ?? {});
    } catch (error) {
      if (!(error instanceof OverlayError)) throw error;
      stepStatus('preflight', 'failed', error.message);
      throw new Failure(2, `preflight: ${error.message}`);
    }
    const { overlay, summary } = overlayResult;
    if (options.requireSigned && !summary.signed) {
      const message = `${ENV.SIGN_THUMBPRINT} is not set but --require-signed was given; refusing to produce an unsigned release`;
      stepStatus('preflight', 'failed', message);
      throw new Failure(2, `preflight: ${message}`);
    }
    report.signed = summary.signed;
    report.updater = summary.updater;
    report.warnings = [...summary.warnings];
    stepStatus('preflight', 'ok');

    const versions = readVersions(root, deps.readFile);
    const versionCheck = checkVersions(versions);
    if (!versionCheck.ok) {
      stepStatus('verify-versions', 'failed', versionCheck.problems.join('; '));
      throw new Failure(1, `verify-versions: ${versionCheck.problems.join('; ')}`);
    }
    const { version } = versionCheck;
    report.version = version;
    stepStatus('verify-versions', 'ok', version);

    // Feed URLs: explicit configuration wins, otherwise GitHub Releases is derived from GITHUB_REPOSITORY.
    const feedConfig = resolveUpdaterConfig(deps.env ?? {}, { version });
    let baseUrl = feedConfig.baseUrl;
    if (feedConfig.baseUrlSource === 'explicit') {
      try {
        baseUrl = normalizeBaseUrl(feedConfig.baseUrl);
      } catch (error) {
        if (!(error instanceof UpdaterFeedError)) throw error;
        stepStatus('preflight', 'failed', error.message);
        throw new Failure(2, `preflight: ${error.message}`);
      }
    }
    report.updaterFeed = {
      endpoints: feedConfig.endpoints,
      endpointsSource: feedConfig.endpointsSource,
      baseUrl,
      baseUrlSource: feedConfig.baseUrlSource,
    };

    say(`${PRODUCT_NAME} release build ${version}${options.dryRun ? ' (dry run: nothing is built, written or started)' : ''}`);
    for (const line of describeSummary(summary)) say(`  ${line}`);
    for (const endpoint of feedConfig.endpoints) say(`  update endpoint (${feedConfig.endpointsSource}): ${endpoint}`);
    if (baseUrl !== undefined) say(`  update base URL (${feedConfig.baseUrlSource}${feedConfig.enabled ? '' : ', inactive: updater disabled'}): ${baseUrl}`);
    if (!summary.signed) say('  the installer will be UNSIGNED: Windows SmartScreen will warn when it is run');

    if (options.dryRun) {
      displayPlan.forEach((step, index) => {
        say(`  ${index + 1}. ${step.id}: ${step.title}`);
        if (step.command) say(`       ${step.command.join(' ')}`);
      });
      return finish(0);
    }

    // ---- real run
    const outDir = resolve(root, options.out);
    const plan = planRelease({ out: outDir });
    const overlayPath = join(outDir, OVERLAY_FILE);
    deps.mkdir(outDir);
    deps.writeFile(overlayPath, renderOverlay(overlay));
    stepStatus('overlay', 'ok');
    say(`  overlay written: ${join(options.out, OVERLAY_FILE)}`);

    const [command, ...args] = plan.find((step) => step.id === 'tauri-build').command;
    say(`  building: ${[command, ...args].join(' ')}`);
    const built = deps.spawn(command, args, { cwd: root, env: { ...deps.env } });
    if (!built || built.status !== 0) {
      stepStatus('tauri-build', 'failed', `exit ${built?.status ?? 'unknown'}`);
      throw new Failure(1, `tauri build failed (exit ${built?.status ?? 'unknown'})`);
    }
    stepStatus('tauri-build', 'ok');

    const bundleDir = join(root, ...BUNDLE_DIR);
    const installerName = expectedInstallerName(PRODUCT_NAME, version);
    const produced = new Set(deps.listDir(bundleDir));
    if (!produced.has(installerName) || !deps.exists(join(bundleDir, installerName))) {
      stepStatus('collect-artifacts', 'failed', `${installerName} was not produced`);
      throw new Failure(1, `the build did not produce ${installerName} in ${join(...BUNDLE_DIR)}`);
    }
    const artifactNames = [installerName];
    if (produced.has(`${installerName}.sig`)) artifactNames.push(`${installerName}.sig`);
    for (const name of artifactNames) deps.copyFile(join(bundleDir, name), join(outDir, name));
    stepStatus('collect-artifacts', 'ok', artifactNames.join(', '));

    const files = artifactNames.map((name) => {
      const path = join(outDir, name);
      return { name, sha256: sha256Hex(deps.readFile(path)), size: deps.stat(path).size };
    });

    // The update feed exists only for a SIGNED update artifact and a configured https base URL.
    const feedFiles = [];
    const signatureName = `${installerName}.sig`;
    if (baseUrl !== undefined && produced.has(signatureName)) {
      const feed = buildUpdaterFeed({
        version,
        installerName,
        signature: String(deps.readFile(join(bundleDir, signatureName))),
        baseUrl,
      });
      feedFiles.push({ name: 'latest.json', text: renderUpdaterFeed(feed) });
    } else if (baseUrl !== undefined) {
      report.warnings.push(`latest.json was not generated: no signed update artifact (${signatureName}) was produced`);
    } else if (produced.has(signatureName)) {
      report.warnings.push(`latest.json was not generated: no update base URL (set GITHUB_REPOSITORY or ${BASE_URL_ENV})`);
    }

    const exePath = join(root, ...EXE_PATH);
    if (!deps.exists(exePath)) {
      stepStatus('size-report', 'failed', 'jason-shell.exe is missing');
      throw new Failure(1, `the build did not leave ${join(...EXE_PATH)}`);
    }
    const { sections } = parsePeSections(Buffer.from(deps.readFile(exePath)));
    const sizes = buildSizeReport({
      exe: { name: basename(exePath), bytes: deps.stat(exePath).size, sections },
      installer: { name: installerName, bytes: files[0].size },
    });
    const sizeText = formatSizeReport(sizes);
    const commit = resolveCommit(deps);
    const manifestText = renderManifest(buildManifest({ version, commit, signed: summary.signed, updater: summary.updater, files: files.filter((file) => !file.name.endsWith('.sig')) }));

    // SHA256SUMS covers EVERY published file except itself (installer, signature, feed, manifest, size report), so the
    // publish job can verify exact names. The texts are final here, so they are hashed before they are written.
    const generated = [...feedFiles, { name: 'release-manifest.json', text: manifestText }, { name: 'size-report.txt', text: sizeText }];
    for (const file of feedFiles) deps.writeFile(join(outDir, file.name), file.text);
    deps.writeFile(
      join(outDir, 'SHA256SUMS.txt'),
      buildChecksums([...files.map(({ name, sha256 }) => ({ name, sha256 })), ...generated.map(({ name, text }) => ({ name, sha256: sha256Hex(text) }))]),
    );
    stepStatus('checksums', 'ok');
    deps.writeFile(join(outDir, 'size-report.txt'), sizeText);
    stepStatus('size-report', 'ok');
    deps.writeFile(join(outDir, 'release-manifest.json'), manifestText);
    stepStatus('manifest', 'ok');
    for (const warning of report.warnings) say(`  warning: ${warning}`);

    say(`  executable ${formatBytes(sizes.exe.bytes)}, installer ${formatBytes(files[0].size)} (${summary.signed ? 'signed' : 'UNSIGNED'})`);
    say(`  artifacts: ${options.out}`);
    return finish(0);
  } catch (error) {
    if (!(error instanceof Failure)) {
      const message = error instanceof Error ? error.message : String(error);
      logError(`release build failed: ${message}`);
      return finish(1);
    }
    logError(`release build failed: ${error.message}`);
    return finish(error.exitCode);
  }

  function finish(exitCode) {
    if (options.json) deps.log(JSON.stringify(report, null, 2));
    return { exitCode, report };
  }
}

function resolveCommit(deps) {
  const fromEnv = deps.env?.GITHUB_SHA;
  if (typeof fromEnv === 'string' && /^[0-9a-f]{40}$/.test(fromEnv)) return fromEnv;
  const result = deps.capture('git', ['rev-parse', 'HEAD']);
  const commit = String(result.stdout ?? '').trim();
  if (result.status !== 0 || !/^[0-9a-f]{40}$/.test(commit)) throw new Failure(1, 'could not determine the git commit (set GITHUB_SHA or run inside a git checkout)');
  return commit;
}

async function main(argv) {
  let options;
  try {
    options = parseArgs(argv);
  } catch (error) {
    if (error.code !== 'usage') throw error;
    console.error(`${error.message}\nusage: node scripts/release/build.mjs [--dry-run] [--json] [--out <dir>] [--require-signed]`);
    return 2;
  }
  return (await runRelease(options, defaultDeps())).exitCode;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).then((code) => {
    process.exitCode = code;
  });
}
