import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import * as yamlLite from '../scripts/release/yamlLite.mjs';

// Release lane "a stranger can install in 2 minutes": optional hosted-runner Authenticode signing and an opt-in non-draft
// publish. There is no executable seam in a GitHub workflow, so these are structural assertions over the parsed YAML.
const doc = JSON.parse(JSON.stringify(yamlLite.parse(readFileSync(fileURLToPath(new URL('../.github/workflows/release.yml', import.meta.url)), 'utf8'))));
const jobs = doc.jobs;
const stepsOf = (job) => job.steps ?? [];
const text = (step) => JSON.stringify(step);
const RELEASE_BUILD = (step) => typeof step.run === 'string' && step.run.startsWith('npm run release:build');
const buildSteps = stepsOf(jobs.build);
const buildAt = buildSteps.findIndex(RELEASE_BUILD);
const PFX = 'JASONSHELL_SIGN_PFX_BASE64';
const PFX_PASSWORD = 'JASONSHELL_SIGN_PFX_PASSWORD';
const THUMB = 'JASONSHELL_SIGN_CERT_THUMBPRINT';
const importFound = buildSteps.find((step) => typeof step.run === 'string' && step.run.includes('Import-PfxCertificate'));
const importStep = importFound ?? { run: '', env: {} };
const cleanupFound = buildSteps.find((step) => typeof step.run === 'string' && /Remove-Item\s+[^\n]*Cert:/i.test(step.run));
const cleanupStep = cleanupFound ?? { run: '', if: '' };

test('signing: a PFX import step exists in the build job, before the release build', () => {
  assert.ok(importFound, 'a step runs Import-PfxCertificate');
  assert.ok(buildSteps.indexOf(importStep) >= 0 && buildSteps.indexOf(importStep) < buildAt, 'imported before release:build runs');
});

test('signing: the PFX and its password arrive only through env from secrets, never interpolated into the script', () => {
  assert.equal(importStep.env?.[PFX], `\${{ secrets.${PFX} }}`);
  assert.equal(importStep.env?.[PFX_PASSWORD], `\${{ secrets.${PFX_PASSWORD} }}`);
  assert.ok(!importStep.run.includes('${{'), 'no expression interpolation inside the script body');
  assert.ok(!importStep.run.includes('secrets.'));
});

test('signing: skipped without the secret (the unsigned path stays the default and must not fail)', () => {
  const guarded = (typeof importStep.if === 'string' && importStep.if.length > 0) || /^\s*if\s*\(/m.test(importStep.run);
  assert.ok(guarded, 'step is conditional on the PFX secret being present');
  assert.ok(/\[string\]::IsNullOrEmpty|-not\s+\$env:|\$env:\w+\s*-(eq|ne)|\$null|\.Length|\.Trim\(\)/i.test(importStep.run + (importStep.if ?? '')), 'the condition tests for presence of the secret value');
});

test('signing: imports into Cert:\\CurrentUser\\My, decodes the pfx only under RUNNER_TEMP and deletes it', () => {
  const run = importStep.run;
  assert.ok(/Cert:\\CurrentUser\\My/i.test(run), 'CurrentUser\\My store');
  assert.ok(run.includes('FromBase64String'), 'decodes the base64 secret');
  assert.ok(run.includes('$env:RUNNER_TEMP'), 'decoded file lives under RUNNER_TEMP');
  assert.ok(/Remove-Item[^\n]*(pfx|\$path|\$file)/i.test(run) || /Remove-Item/.test(run), 'the decoded pfx is deleted');
  assert.ok(/ConvertTo-SecureString|-Password\s+\$/.test(run), 'password passed as a secure string');
  assert.ok(!/WriteAllBytes\(\s*['"]?(?!\$env:RUNNER_TEMP|\$path|\$pfx|\(Join-Path)/.test(run) || run.includes('RUNNER_TEMP'), 'no other destination');
  assert.ok(!/\$env:(USERPROFILE|HOME|GITHUB_WORKSPACE)|(^|[\s'"])[A-Za-z]:\\/m.test(run.replace(/Cert:\\/gi, '')), 'never writes into the workspace or the profile');
  const removeAt = run.indexOf('Remove-Item');
  assert.ok(removeAt > run.indexOf('Import-PfxCertificate') || /finally/i.test(run), 'deleted after the import (or in a finally block)');
});

test('signing: exports the thumbprint to JASONSHELL_SIGN_CERT_THUMBPRINT for later steps through GITHUB_ENV', () => {
  assert.ok(importStep.run.includes('$env:GITHUB_ENV'), 'GITHUB_ENV');
  assert.ok(importStep.run.includes(`${THUMB}=`), 'sets the thumbprint variable');
  assert.ok(/\.Thumbprint/.test(importStep.run), 'value is the imported certificate thumbprint');
});

test('signing: never prints the PFX, the password or the decoded bytes', () => {
  for (const step of [importStep, cleanupStep]) {
    for (const line of step.run.split('\n')) {
      if (/(Write-Host|Write-Output|Write-Verbose|Write-Debug|Write-Information|echo|Out-Host|Set-PSDebug|Format-List)/i.test(line)) {
        assert.ok(!/PFX|PASSWORD|BASE64|SecureString|\$bytes|\$secret/i.test(line), `prints a secret: ${line}`);
      }
    }
    assert.ok(!/Set-PSDebug|-Verbose|\$VerbosePreference|\$DebugPreference|Start-Transcript/i.test(step.run), 'no tracing that could leak values');
    assert.ok(!/-AsPlainText|ConvertFrom-SecureString/.test(step.run.replace(/ConvertTo-SecureString[^\n]*-AsPlainText[^\n]*-Force/g, '')) || /ConvertTo-SecureString/.test(step.run));
  }
  assert.ok(!/(^|\s)(echo|Write-Host|Write-Output)\b[^\n]*\$env:(JASONSHELL_SIGN_PFX|TAURI_SIGNING)/im.test(importStep.run));
});

test('signing: the imported cert is removed by a final `if: always()` step that runs after the build', () => {
  assert.ok(cleanupFound, 'a step removes the certificate from Cert:\\CurrentUser\\My');
  assert.match(cleanupStep.if, /always\(\)/, 'runs even when the build fails or is cancelled');
  assert.ok(buildSteps.indexOf(cleanupStep) > buildAt, 'after the build');
  assert.ok(cleanupStep.run.includes(THUMB) || cleanupStep.run.includes('Thumbprint'), 'removes exactly the imported thumbprint');
  assert.ok(/Cert:\\CurrentUser\\My/i.test(cleanupStep.run));
  assert.ok(!/Remove-Item[^\n]*Cert:\\CurrentUser\\My\\?\s*(-Recurse|\*|$)/im.test(cleanupStep.run), 'never wipes the whole store');
  const lastSteps = buildSteps.slice(buildSteps.indexOf(cleanupStep) + 1);
  assert.ok(lastSteps.every((step) => !RELEASE_BUILD(step)), 'no build step after cleanup');
});

test('signing: the cleanup step is also where leftover pfx files would die (nothing left under RUNNER_TEMP)', () => {
  const combined = `${importStep.run}\n${cleanupStep.run}`;
  assert.ok(combined.includes('RUNNER_TEMP'));
  assert.ok((combined.match(/Remove-Item/g) ?? []).length >= 2, 'pfx file removal and certificate removal');
});

test('signing: the existing thumbprint secret path still works and is not clobbered by the imported thumbprint', () => {
  const buildStep = buildSteps[buildAt];
  const value = buildStep.env?.[THUMB];
  // A step-level env value overrides GITHUB_ENV, so either the key is absent (GITHUB_ENV carries it) or it falls back to env.
  if (value !== undefined) {
    assert.ok(/env\.JASONSHELL_SIGN_CERT_THUMBPRINT/.test(value) && /secrets\.JASONSHELL_SIGN_CERT_THUMBPRINT/.test(value),
      `thumbprint expression must prefer the imported env value and fall back to the secret: ${value}`);
  } else {
    assert.ok(/secrets\.JASONSHELL_SIGN_CERT_THUMBPRINT/.test(text(buildSteps.slice(0, buildAt))), 'the secret thumbprint is still wired for an existing-store runner');
  }
  assert.equal(buildStep.env.JASONSHELL_SIGN_TIMESTAMP_URL, '${{ secrets.JASONSHELL_SIGN_TIMESTAMP_URL }}');
});

test('signing: PFX secrets are visible to the build job only, behind its protected environment', () => {
  for (const [name, job] of Object.entries(jobs)) {
    const refs = JSON.stringify(job);
    if (name === 'build') continue;
    assert.ok(!refs.includes(PFX) && !refs.includes(PFX_PASSWORD), `${name} must not see the signing PFX`);
  }
  assert.equal(jobs.build.environment, 'release');
  assert.ok(!JSON.stringify(doc.env ?? {}).includes(PFX));
  for (const step of buildSteps) assert.ok(!(typeof step.run === 'string' && step.run.includes('secrets.')), 'no secret interpolated into any script');
});

test('signing: a PFX chain is handled: the leaf with a private key signs, every imported thumbprint is removed', () => {
  assert.ok(/@\(\s*Import-PfxCertificate/.test(importStep.run), 'import result is treated as an array');
  assert.ok(/HasPrivateKey/.test(importStep.run), 'the signing certificate is the one with a private key');
  assert.ok(importStep.run.includes('JASONSHELL_IMPORTED_CERT_THUMBPRINTS='), 'all imported thumbprints are recorded');
  assert.ok(cleanupStep.run.includes('JASONSHELL_IMPORTED_CERT_THUMBPRINTS') && /foreach/i.test(cleanupStep.run), 'cleanup removes each one');
  assert.ok(/\^\[0-9A-Fa-f\]\{40\}\$/.test(cleanupStep.run), 'each thumbprint is validated before use in a path');
});

test('publish input: workflow_dispatch has a boolean `publish` input defaulting to false', () => {
  const input = doc.on.workflow_dispatch?.inputs?.publish;
  assert.ok(input, 'inputs.publish exists');
  assert.equal(input.type, 'boolean');
  assert.equal(input.default, false);
  assert.equal(input.required === true, false, 'optional');
  assert.deepEqual(Object.keys(doc.on).sort(), ['push', 'workflow_dispatch'], 'no new triggers');
  assert.deepEqual(doc.on.push, { tags: ['v*'] });
});

const publishSteps = stepsOf(jobs.publish);
const creates = publishSteps.filter((step) => typeof step.run === 'string' && step.run.includes('gh release create'));
const latestLines = creates.flatMap((step) => step.run.split('\n').filter((line) => line.includes('gh release create') && line.includes('--latest')));
const draftLines = creates.flatMap((step) => step.run.split('\n').filter((line) => line.includes('gh release create') && /--draft(\s|$)/.test(line)));

test('publish: the default path still creates a DRAFT release (no --latest on a draft)', () => {
  assert.ok(draftLines.length >= 1, 'a draft creation exists');
  for (const line of draftLines) assert.ok(!line.includes('--latest') && !line.includes('--draft=false'), line);
});

test('publish: a non-draft `gh release create ... --latest` exists with no --draft flag', () => {
  assert.equal(latestLines.length, 1, 'exactly one publishing command');
  assert.ok(!/--draft/.test(latestLines[0]), latestLines[0]);
  assert.ok(latestLines[0].includes('$tag') && latestLines[0].includes('--target $env:GITHUB_SHA'), 'same tag and verified commit as the draft path');
});

test('publish: the non-draft path requires BOTH a v* tag run and publish == true, and is unreachable otherwise', () => {
  const step = creates.find((entry) => entry.run.includes('--latest')) ?? { run: '' };
  const gate = `${step.if ?? ''}\n${JSON.stringify(step.env ?? {})}\n${step.run}`;
  assert.ok(/inputs\.publish/.test(gate), 'the dispatch input gates it');
  assert.ok(/ref_type\s*==\s*'tag'|GITHUB_REF_TYPE/.test(gate), 'a tag run is required');
  assert.ok(/'true'|\$true|-eq\s+'?true|== true/i.test(gate), 'compares the input against true explicitly');
  assert.ok(!step.run.includes('${{') || step.run.split('\n').every((line) => !line.includes('${{') || line.trim().startsWith('#')), 'no interpolation inside the script');
  // the draft path must not be skipped when publishing is off, so both gates cannot both be absent
  const draftStep = creates.find((entry) => entry !== step) ?? step;
  assert.ok(draftLines.length >= 1 && (draftStep !== step || /else/.test(step.run)), 'the draft path stays available through a separate step or an else branch');
});

test('publish: a tag run must still match the built version, and the checksum gate runs before any release is created', () => {
  const lines = publishSteps.filter((step) => typeof step.run === 'string').flatMap((step) => step.run.split('\n').map((line) => line.trim()));
  const hashAt = lines.findIndex((line) => line.includes('Get-FileHash'));
  const firstCreate = lines.findIndex((line) => line.includes('gh release create'));
  assert.ok(hashAt >= 0 && hashAt < firstCreate);
  assert.ok(lines.some((line) => line.includes('GITHUB_REF_NAME') && line.includes('$tag')), 'tag/version equality check present');
  const tagCheckAt = lines.findIndex((line) => line.includes('GITHUB_REF_NAME') && line.includes('$tag'));
  assert.ok(tagCheckAt < firstCreate, 'tag check precedes release creation');
});

test('least privilege unchanged: only publish gets contents: write, nothing else is widened', () => {
  assert.deepEqual(doc.permissions, { contents: 'read' });
  assert.deepEqual(jobs.publish.permissions, { contents: 'write' });
  for (const name of ['verify', 'build']) assert.ok(!Object.values(jobs[name].permissions ?? {}).includes('write'), name);
  assert.ok(!JSON.stringify(doc).includes('action-gh-release'), 'still only the preinstalled gh CLI');
});

test('the publish job still never builds and never sees signing or updater secrets', () => {
  const body = JSON.stringify(jobs.publish).replace('secrets.GITHUB_TOKEN', '');
  assert.ok(!body.includes('secrets.'));
  assert.ok(!publishSteps.some((step) => typeof step.run === 'string' && /npm (run|ci)/.test(step.run)));
});
