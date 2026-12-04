import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import * as yamlLite from '../scripts/release/yamlLite.mjs';

// Tier 3 item 5: .github/workflows/release.yml. Structured checks over the parsed workflow (strict YAML subset parser);
// nothing here reads workflow text with regexes. Contract: item5-contract.md section "Workflow".
const path = (relative) => fileURLToPath(new URL(`../${relative}`, import.meta.url));
// The JSON round trip turns the parsed workflow into plain data, so every assertion below is structural.
const doc = JSON.parse(JSON.stringify(yamlLite.parse(readFileSync(path('.github/workflows/release.yml'), 'utf8'))));
const jobs = doc.jobs ?? {};
const jobEntries = Object.entries(jobs);
const stepsOf = (job) => job.steps ?? [];
const allSteps = jobEntries.flatMap(([name, job]) => stepsOf(job).map((step) => ({ job: name, step })));
const runLines = (job) => stepsOf(job).flatMap((step) => (typeof step.run === 'string' ? step.run.split('\n').map((line) => line.trim()).filter(Boolean) : []));
const SHA = /^[0-9a-f]{40}$/;
const PINNED = /^(v\d+(\.\d+){0,2}|\d+\.\d+\.\d+|[0-9a-f]{40})$/;

test('triggers: manual dispatch and v* tags only', () => {
  assert.deepEqual(Object.keys(doc.on).sort(), ['push', 'workflow_dispatch']);
  assert.deepEqual(doc.on.push, { tags: ['v*'] }, 'push only on tags, never on branches');
  for (const forbidden of ['pull_request', 'pull_request_target', 'workflow_run', 'schedule', 'issue_comment', 'repository_dispatch']) {
    assert.ok(!Object.hasOwn(doc.on, forbidden), `${forbidden} must not trigger a release`);
  }
});

test('least privilege: read-only by default, write only on the publish job and only contents', () => {
  assert.deepEqual(doc.permissions, { contents: 'read' });
  for (const [name, job] of jobEntries) {
    if (name === 'publish') {
      assert.deepEqual(job.permissions, { contents: 'write' }, 'publish needs contents: write and nothing else');
    } else {
      assert.ok(job.permissions === undefined || job.permissions.contents === 'read', `${name} must not widen permissions`);
      assert.ok(!Object.values(job.permissions ?? {}).includes('write'), `${name} must not write`);
    }
  }
  const everyPermission = [doc.permissions, ...jobEntries.map(([, job]) => job.permissions)].filter(Boolean);
  for (const permissions of everyPermission) {
    for (const scope of ['id-token', 'packages', 'actions', 'pull-requests', 'issues', 'checks', 'deployments']) {
      assert.ok(!Object.hasOwn(permissions, scope), `${scope} is never needed`);
    }
  }
});

test('job graph: verify -> build -> publish, all on Windows with timeouts and no continue-on-error', () => {
  assert.deepEqual(Object.keys(jobs), ['verify', 'build', 'publish']);
  assert.deepEqual([jobs.build.needs].flat(), ['verify']);
  assert.deepEqual([jobs.publish.needs].flat(), ['build']);
  for (const [name, job] of jobEntries) {
    assert.equal(job['runs-on'], 'windows-latest', `${name} runs-on`);
    assert.equal(typeof job['timeout-minutes'], 'number', `${name} timeout-minutes`);
    assert.ok(job['timeout-minutes'] > 0 && job['timeout-minutes'] <= 120, `${name} timeout is bounded`);
    assert.ok(!Object.hasOwn(job, 'continue-on-error'), `${name} must block`);
  }
});

test('release runs are never cancelled midway and never overlap for one ref', () => {
  assert.equal(doc.concurrency['cancel-in-progress'], false);
  assert.ok(typeof doc.concurrency.group === 'string' && doc.concurrency.group.length > 0);
});

test('gates: the verify job runs every blocking gate and the version/tag check', () => {
  const lines = runLines(jobs.verify);
  for (const command of [
    'npm ci', 'npm run check', 'npm run test:node', 'npm run test:component', 'npm run test:text-ratchet',
    'npm run cargo:fmt', 'npm run cargo:clippy', 'npm run cargo:test',
  ]) assert.ok(lines.includes(command), `verify runs ${command}`);
  assert.ok(lines.some((line) => line.startsWith('npm run release:verify-versions')), 'version check');
  assert.ok(lines.some((line) => line.includes('--tag')), 'on tag pushes the version check receives the tag');
});

test('build runs the release script after npm ci and uploads the artifact set', () => {
  const lines = runLines(jobs.build);
  assert.ok(lines.includes('npm ci'));
  const buildAt = lines.findIndex((line) => line.startsWith('npm run release:build'));
  assert.ok(buildAt > lines.indexOf('npm ci'), 'release:build after npm ci');
  assert.ok(!lines.some((line) => line.includes('--dry-run')), 'the real build is not a dry run');
  const upload = stepsOf(jobs.build).find((step) => typeof step.uses === 'string' && step.uses.startsWith('actions/upload-artifact@'));
  assert.ok(upload, 'artifacts are uploaded for the publish job');
  assert.equal(upload.with['if-no-files-found'], 'error', 'an empty build output fails the job');
});

test('only the build job can see signing material, and only through a protected environment', () => {
  const secretRefs = (value) => JSON.stringify(value).match(/secrets\.[A-Za-z0-9_]+/g) ?? [];
  for (const [name, job] of jobEntries) {
    const names = secretRefs(job).filter((ref) => ref !== 'secrets.GITHUB_TOKEN');
    if (names.length > 0) {
      assert.equal(name, 'build', `${name} must not reference signing secrets`);
      assert.ok(typeof job.environment === 'string' || typeof job.environment?.name === 'string', 'secrets only behind a deployment environment');
    }
  }
  for (const { job, step } of allSteps) {
    assert.ok(!JSON.stringify(step.run ?? '').includes('secrets.'), `${job}: secrets are passed through env, never interpolated into run`);
    assert.ok(!JSON.stringify(step.run ?? '').includes('github.event'), `${job}: no event data interpolated into scripts`);
    assert.ok(!JSON.stringify(step.run ?? '').includes('head_ref'), `${job}: no branch names interpolated into scripts`);
  }
  assert.ok(!JSON.stringify(doc.env ?? {}).includes('secrets.'), 'no workflow-level secret env');
});

test('every action is pinned to a major tag, version tag or commit SHA (never a branch)', () => {
  const uses = allSteps.map(({ step }) => step.uses).filter(Boolean);
  assert.ok(uses.length > 0);
  for (const reference of uses) {
    const [action, ref] = reference.split('@');
    assert.ok(ref, `${reference} has a ref`);
    assert.ok(PINNED.test(ref), `${reference} must not float on a branch`);
    assert.ok(!['master', 'main', 'latest'].includes(ref));
    assert.ok(/^[\w.-]+\/[\w./-]+$/.test(action));
  }
  const thirdParty = uses.filter((reference) => !/^(actions|dtolnay|Swatinem)\//.test(reference));
  for (const reference of thirdParty) assert.ok(SHA.test(reference.split('@')[1]), `${reference}: third-party actions must be pinned by SHA`);
});

test('checkouts do not persist credentials and build from the triggering ref', () => {
  const checkouts = allSteps.filter(({ step }) => typeof step.uses === 'string' && step.uses.startsWith('actions/checkout@'));
  assert.ok(checkouts.length >= 2);
  for (const { job, step } of checkouts) assert.equal(step.with?.['persist-credentials'], false, `${job}: persist-credentials`);
  assert.ok(!allSteps.some(({ step }) => step.with?.ref !== undefined && String(step.with.ref).includes('github.event')), 'no ref from event data');
});

test('publish creates DRAFT releases by default; exactly one explicitly gated --latest path exists and nothing flips a draft', () => {
  const lines = runLines(jobs.publish);
  const create = lines.filter((line) => line.includes('gh release'));
  assert.ok(create.some((line) => line.includes('gh release create')), 'publish uses gh release create');
  const creates = create.filter((entry) => entry.includes('gh release create'));
  assert.ok(creates.some((line) => line.split(/\s+/).includes('--draft')), 'the draft path stays');
  assert.equal(creates.filter((line) => line.includes('--latest')).length, 1, 'exactly one non-draft publish command');
  for (const line of creates) {
    if (line.includes('--latest')) {
      assert.ok(!line.includes('--draft'), `the publish path has no draft flag: ${line}`);
      const step = stepsOf(jobs.publish).find((entry) => typeof entry.run === 'string' && entry.run.includes(line));
      assert.match(step.if, /github\.ref_type == 'tag'/, 'gated on a tag run');
      assert.match(step.if, /inputs\.publish == true/, 'gated on the explicit publish input');
    } else {
      assert.ok(line.split(/\s+/).includes('--draft'), `draft flag present: ${line}`);
    }
    assert.ok(!line.includes('--prerelease=false') && !line.includes('--draft=false'), line);
  }
  assert.ok(!create.some((line) => /gh release (edit|upload)/.test(line)), 'a draft is never flipped by gh release edit');
  const everyRun = allSteps.map(({ step }) => step.run ?? '').join('\n');
  assert.ok(!everyRun.includes('--draft=false') && !everyRun.includes('draft: false'));
  assert.ok(!allSteps.some(({ step }) => typeof step.uses === 'string' && step.uses.includes('action-gh-release')), 'drafts are created with the preinstalled gh CLI, no extra third-party action');
});

test('publish uploads the installer, SHA256SUMS.txt, the manifest and the size report from the build artifact', () => {
  const download = stepsOf(jobs.publish).find((step) => typeof step.uses === 'string' && step.uses.startsWith('actions/download-artifact@'));
  assert.ok(download, 'publish downloads the build artifact instead of rebuilding');
  const text = runLines(jobs.publish).join('\n');
  for (const file of ['SHA256SUMS.txt', 'release-manifest.json', 'size-report.txt']) assert.ok(text.includes(file), `${file} is published`);
  assert.ok(text.includes('-setup.exe'), 'the installer is published');
  assert.ok(!runLines(jobs.publish).some((line) => line.startsWith('npm ')), 'publish never builds');
});

test('the publish job verifies the checksum file before uploading anything', () => {
  const lines = runLines(jobs.publish);
  const verifyAt = lines.findIndex((line) => line.includes('SHA256SUMS.txt') && (line.includes('Get-FileHash') || line.includes('sha256sum') || line.includes('release:verify-checksums')));
  const uploadAt = lines.findIndex((line) => line.includes('gh release'));
  assert.ok(verifyAt >= 0, 'a checksum verification step exists');
  assert.ok(verifyAt < uploadAt, 'verification happens before the release is created');
});

test('tag pushes and manual dispatches are handled: the version check is skipped only when there is no tag', () => {
  const tagAware = stepsOf(jobs.verify).filter((step) => typeof step.run === 'string' && step.run.includes('--tag'));
  assert.ok(tagAware.length >= 1);
  for (const step of tagAware) {
    assert.ok(typeof step.env?.TAG === 'string' || typeof step.if === 'string', 'tag value arrives via env or is guarded by `if`');
    assert.ok(!step.run.includes('${{'), 'no expression interpolation inside the script body');
  }
});

const ciDoc = JSON.parse(JSON.stringify(yamlLite.parse(readFileSync(path('.github/workflows/windows-ci.yml'), 'utf8'))));

test('toolchain: installed with rustup at exactly the version the CI workflow pins (windowsCiWorkflow ties that pin to rust-toolchain.toml)', () => {
  const pinned = ciDoc.env.RUST_TOOLCHAIN;
  for (const name of ['verify', 'build']) {
    const install = runLines(jobs[name]).filter((line) => line.startsWith('rustup toolchain install'));
    assert.equal(install.length, 1, `${name}: one toolchain install`);
    const words = install[0].split(' ');
    assert.equal(words[3], pinned, `${name}: toolchain version`);
    assert.ok(words.includes('--profile') && words.includes('minimal'));
  }
  const verifyWords = runLines(jobs.verify).find((line) => line.startsWith('rustup toolchain install')).split(' ');
  for (const component of ['clippy', 'rustfmt']) assert.ok(verifyWords.includes(component), `verify needs ${component}`);
});

test('no third-party action runs in the release workflow at all (first-party actions and the cache action only)', () => {
  for (const { job, step } of allSteps) {
    if (typeof step.uses !== 'string') continue;
    assert.ok(/^(actions|Swatinem)\//.test(step.uses), `${job}: ${step.uses}`);
  }
});

test('release builds start clean: the build job restores no cache and the verify job never saves one', () => {
  const usesOf = (name) => stepsOf(jobs[name]).map((step) => step.uses).filter(Boolean);
  assert.ok(!usesOf('build').some((reference) => reference.startsWith('Swatinem/rust-cache') || reference.startsWith('actions/cache')));
  const cache = stepsOf(jobs.verify).find((step) => typeof step.uses === 'string' && step.uses.startsWith('Swatinem/rust-cache'));
  assert.equal(cache.with['save-if'], false, 'a tag run must not publish a cache');
});

test('the artifact name uploaded by build is the one publish downloads, and the paths are the documented release files', () => {
  const upload = stepsOf(jobs.build).find((step) => String(step.uses).startsWith('actions/upload-artifact@'));
  const download = stepsOf(jobs.publish).find((step) => String(step.uses).startsWith('actions/download-artifact@'));
  assert.equal(upload.with.name, download.with.name);
  const uploaded = upload.with.path.split('\n').map((line) => line.trim()).filter(Boolean);
  for (const file of ['dist-release/SHA256SUMS.txt', 'dist-release/release-manifest.json', 'dist-release/size-report.txt']) assert.ok(uploaded.includes(file), file);
  assert.ok(uploaded.some((entry) => entry.endsWith('-setup.exe')));
});

test('only the build job selects an environment', () => {
  assert.equal(jobs.build.environment, 'release');
  assert.equal(jobs.verify.environment, undefined);
  assert.equal(jobs.publish.environment, undefined);
});

test('verify is not weaker than Windows CI: every blocking npm lane there is run here (browser, ram and the frontend build are explicit exemptions)', () => {
  const ciCommands = Object.values(ciDoc.jobs)
    .filter((job) => job['continue-on-error'] !== true)
    .flatMap((job) => job.steps.map((step) => step.run))
    .filter((run) => typeof run === 'string' && run.startsWith('npm run '));
  const have = new Set(runLines(jobs.verify));
  const exempt = new Set(['npm run build', 'npm run test:browser', 'npm run test:ram']);
  assert.deepEqual(ciCommands.filter((command) => !have.has(command) && !exempt.has(command)), []);
});

const REF_GUARD = "${{ github.ref_type == 'tag' || github.ref_name == github.event.repository.default_branch }}";

test('build and publish run only for a version tag or the default branch; verify alone runs for any other dispatch', () => {
  assert.equal(jobs.build.if, REF_GUARD);
  assert.equal(jobs.publish.if, REF_GUARD);
  assert.equal(jobs.verify.if, undefined, 'the gates run for every ref (a manual run from a branch is a dry check)');
});

test('a release tag must point at a commit on the default branch (full history, ancestor check, no interpolation in the script)', () => {
  const checkout = stepsOf(jobs.build).find((step) => String(step.uses).startsWith('actions/checkout@'));
  assert.equal(checkout.with['fetch-depth'], 0, 'the ancestor check needs history');
  const guard = stepsOf(jobs.build).find((step) => typeof step.run === 'string' && step.run.includes('merge-base --is-ancestor'));
  assert.ok(guard, 'ancestor check exists');
  assert.equal(guard.if, "${{ github.ref_type == 'tag' }}");
  assert.equal(guard.env.DEFAULT_BRANCH, '${{ github.event.repository.default_branch }}', 'the branch name reaches the script as an environment variable');
  assert.ok(!guard.run.includes('${{'), 'no expression interpolation inside the script');
  const order = stepsOf(jobs.build).map((step) => step.run ?? step.uses);
  assert.ok(order.indexOf(guard.run) < order.findIndex((entry) => String(entry).startsWith('npm run release:build')), 'checked before anything is built');
});

test('the draft is created from the verified commit and the exact set of checksummed names', () => {
  const lines = runLines(jobs.publish);
  const create = lines.find((line) => line.startsWith('gh release create'));
  assert.ok(create.includes('--draft') && create.includes('--target $env:GITHUB_SHA'), 'draft on the built commit');
  const verifyAt = lines.findIndex((line) => line.includes('Get-FileHash'));
  assert.ok(verifyAt >= 0 && verifyAt < lines.indexOf(create), 'hashes are verified before the release exists');
  const latest = lines.find((line) => line.startsWith('gh release create') && line.includes('--latest'));
  assert.ok(latest.includes('--target $env:GITHUB_SHA') && verifyAt < lines.indexOf(latest), 'the gated publish also uses the verified commit and follows the checksum gate');
  const all = lines.join('\n');
  for (const name of ['SHA256SUMS.txt', 'release-manifest.json', 'size-report.txt']) assert.ok(all.includes(name), name);
});

test('the update feed base url is public configuration (a variable), never a secret, and the signing key is a secret only in build', () => {
  const buildEnv = stepsOf(jobs.build).find((step) => step.env?.JASONSHELL_UPDATE_BASE_URL !== undefined).env;
  assert.equal(buildEnv.JASONSHELL_UPDATE_BASE_URL, '${{ vars.JASONSHELL_UPDATE_BASE_URL }}');
  assert.equal(buildEnv.TAURI_SIGNING_PRIVATE_KEY, '${{ secrets.TAURI_SIGNING_PRIVATE_KEY }}');
  assert.ok(!JSON.stringify(jobs.verify).includes('secrets.') && !JSON.stringify(jobs.publish).replace('secrets.GITHUB_TOKEN', '').includes('secrets.'));
});
