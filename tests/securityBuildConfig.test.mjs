import assert from 'node:assert/strict';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { JSDOM } from 'jsdom';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { canParsePowerShell, dumpPowerShellFile, within } from './support/psAst.mjs';
import { readRepoFileLf } from './support/repoSource.mjs';

const repoRoot = fileURLToPath(new URL('../', import.meta.url));

// ---------------------------------------------------------------------------
// SEC-09: no Google font origins in the CSP, no unused google-fonts.css assets.
// ---------------------------------------------------------------------------

/** Directive name -> source list, from a CSP string. */
export function parseCsp(policy) {
  const out = {};
  for (const part of policy.split(';').map((p) => p.trim()).filter(Boolean)) {
    const [name, ...sources] = part.split(/\s+/);
    out[name] = sources;
  }
  return out;
}

/** No remote font origin may appear anywhere in the policy: custom fonts are served from the local `font` scheme. */
export function remoteFontCspProblems(policy) {
  const problems = [];
  for (const [directive, sources] of Object.entries(parseCsp(policy))) {
    for (const source of sources) {
      if (/google|gstatic/i.test(source)) problems.push(`${directive} must not contain ${source}`);
    }
  }
  return problems;
}

/** The local font scheme may only appear in exactly style-src and font-src, as both the scheme and the origin. */
export function localFontCspProblems(policy) {
  const problems = [];
  const directives = parseCsp(policy);
  for (const directive of ['style-src', 'font-src']) {
    const sources = directives[directive] ?? [];
    if (!sources.includes('font:')) problems.push(`${directive} must contain font:`);
    if (!sources.includes('http://font.localhost')) problems.push(`${directive} must contain http://font.localhost`);
  }
  for (const [directive, sources] of Object.entries(directives)) {
    if (directive === 'style-src' || directive === 'font-src') continue;
    if (sources.some((source) => /^font:|font[.]localhost/i.test(source))) problems.push(`${directive} must not contain the font scheme`);
  }
  return problems;
}

test('SEC-09 csp and devCsp contain no Google font origin; custom fonts load from the local font: scheme (style-src + font-src)', () => {
  const security = JSON.parse(readRepoFileLf('src-tauri/tauri.conf.json')).app.security;
  for (const key of ['csp', 'devCsp']) {
    assert.equal(typeof security[key], 'string', `${key} must be a string policy`);
    assert.ok(!/fonts[.]googleapis[.]com|fonts[.]gstatic[.]com/i.test(security[key]), `${key} must not mention Google font origins`);
    assert.deepEqual(remoteFontCspProblems(security[key]), [], key);
    assert.deepEqual(localFontCspProblems(security[key]), [], key);
    const directives = parseCsp(security[key]);
    assert.deepEqual(directives['default-src'], ["'self'"], `${key} default-src stays 'self'`);
    assert.deepEqual(directives['style-src'], ["'self'", "'unsafe-inline'", 'font:', 'http://font.localhost'], `${key} style-src`);
    assert.deepEqual(directives['font-src'], ["'self'", 'font:', 'http://font.localhost'], `${key} font-src`);
    assert.ok(!security[key].includes('*'), `${key} has no wildcard source`);
    assert.ok(!/https:/i.test(security[key]), `${key} allows no remote https source`);
  }
});

test('SEC-09 font CSP guards reject widened or remote policies', () => {
  const local = "default-src 'self'; style-src 'self' font: http://font.localhost; font-src 'self' font: http://font.localhost";
  assert.deepEqual(remoteFontCspProblems(local), []);
  assert.deepEqual(localFontCspProblems(local), []);
  assert.equal(remoteFontCspProblems(`${local}; connect-src https://fonts.googleapis.com`).length, 1);
  assert.equal(remoteFontCspProblems(local.replace("'self' font:", "'self' https://fonts.gstatic.com font:")).length, 1);
  assert.equal(remoteFontCspProblems(`${local}; img-src https://*.google.com`).length, 1);
  assert.equal(localFontCspProblems(`${local}; connect-src http://font.localhost`).length, 1);
  assert.equal(localFontCspProblems(`${local}; script-src font:`).length, 1);
  assert.equal(localFontCspProblems("default-src 'self'; style-src 'self'; font-src 'self' font: http://font.localhost").length, 2);
  assert.equal(localFontCspProblems("default-src 'self'; style-src 'self' font: http://font.localhost; font-src 'self'").length, 2);
});

test('SEC-09 its Settings-only install command is declared in ipc/commands.json (main.rs wiring is compiler-enforced)', () => {
  // `mod custom_fonts;` + `custom_fonts::register(..)` in main.rs are compiler-enforced (custom_fonts_tests.rs is mounted under that module
  // and main.rs calls register); the invoke handler is generated from commands.json, asserted structurally below.
  const commands = JSON.parse(readRepoFileLf('src-tauri/ipc/commands.json'));
  const entry = commands.find((command) => command.name === 'install_custom_font');
  assert.ok(entry, 'commands.json lists install_custom_font');
  assert.deepEqual(entry.windows, ['settings-panel'], 'only the Settings window may install fonts');
  assert.equal(entry.path, 'custom_fonts::install_custom_font');
  const windows = JSON.parse(readRepoFileLf('src-tauri/ipc/windows.json'));
  assert.ok(windows['settings-panel'], 'settings-panel is a real window label');
});

test('SEC-09 no google-fonts.css assets remain under src/assets/fonts', () => {
  const fontsDir = path.join(repoRoot, 'src/assets/fonts');
  const leftovers = readdirSync(fontsDir, { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map((entry) => `src/assets/fonts/${entry.name}/google-fonts.css`)
    .filter((relative) => existsSync(path.join(repoRoot, relative)));
  assert.deepEqual(leftovers, [], 'unused remote-font stylesheets must be deleted');
});

function walk(dir, out = []) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === 'node_modules' || entry.name === 'target' || entry.name === 'dist' || entry.name.startsWith('.')) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walk(full, out);
    else if (/\.(ts|js|mjs|svelte|css|html|json)$/.test(entry.name) && statSync(full).size < 2_000_000) out.push(full);
  }
  return out;
}

test('SEC-09 nothing references the removed google-fonts.css files', () => {
  const self = path.join(repoRoot, 'tests/securityBuildConfig.test.mjs');
  const roots = ['src', 'scripts', 'tests'].map((dir) => path.join(repoRoot, dir));
  const files = [...roots.flatMap((dir) => walk(dir)), path.join(repoRoot, 'index.html'), path.join(repoRoot, 'vite.config.ts')].filter((file) => file !== self && existsSync(file));
  const offenders = files.filter((file) => /google-fonts\.css/.test(readFileSync(file, 'utf8'))).map((file) => path.relative(repoRoot, file).replaceAll('\\', '/'));
  assert.deepEqual(offenders, [], 'remove every reference to google-fonts.css');
});

// ---------------------------------------------------------------------------
// SEC-12: notification identity script must be reversible and tightly scoped.
// Checked on the PowerShell AST (parser only, never executed): tests/support/psAst.mjs.
// ---------------------------------------------------------------------------

const identityScript = path.join(repoRoot, 'scripts/register-notification-identity.ps1');
let identityDump;
const identity = () => (identityDump ??= dumpPowerShellFile(identityScript));
const psTest = (name, body) => test(name, { skip: canParsePowerShell ? false : 'PowerShell AST parse is Windows-only' }, body);

const unregisterBlock = (dump) => dump.ifs.find((node) => node.topLevel && node.condition === '$Unregister');
const unquote = (text) => text.replace(/^'|'$/g, '');
/** Value following `-Name` in a command's elements (space-separated parameter syntax). */
const argumentOf = (command, name) => command.elements[command.elements.findIndex((element) => element.toLowerCase() === `-${name.toLowerCase()}`) + 1];
const EQ_OPERATORS = new Set(['Ieq', 'Ceq']);

psTest('SEC-12 script parses and declares an -Unregister switch', () => {
  const dump = identity();
  assert.deepEqual(dump.errors, []);
  assert.deepEqual(dump.params.map((param) => [param.name, param.types[0]]), [['ExecutablePath', 'string'], ['Unregister', 'switch']]);
});

psTest('SEC-12 -Unregister removes exactly what registration created', () => {
  const dump = identity();
  const block = unregisterBlock(dump);
  assert.ok(block, 'top-level if ($Unregister) block missing');
  const inside = within(dump.commands, block.line, block.endLine);
  const names = new Set(inside.map((command) => command.name));
  assert.equal(names.has('Remove-AppxPackage'), true);
  const removals = inside.filter((command) => command.name === 'Remove-Item').map((command) => command.elements.join(' '));
  assert.equal(removals.length, 2, 'certificate removal and package directory removal');
  assert.equal(removals.some((text) => text.includes('$($cert.Thumbprint)')), true, 'certificates are removed by thumbprint');
  assert.equal(removals.some((text) => text.includes('$packageRoot')), true, 'the generated package directory is removed');
  const values = new Set(dump.strings.map((node) => node.value));
  assert.equal(values.has('Cert:\\CurrentUser\\My'), true, 'cleans the CurrentUser\\My store it created into');
  assert.equal(values.has('Cert:\\CurrentUser\\TrustedPeople'), true, 'cleans the CurrentUser\\TrustedPeople store it imported into');
  assert.equal([...values].filter((value) => value.endsWith('notification-package')).length, 1, 'package root is the notification-package directory');
  // Matches by the distinctive identity, never by a loose pattern.
  const subjectTests = dump.binary.filter((node) => node.left === '$_.Subject');
  assert.ok(subjectTests.length >= 2, 'subject is compared in unregister cleanup and certificate reuse');
  assert.deepEqual(subjectTests.filter((node) => !EQ_OPERATORS.has(node.operator) || node.right !== '$publisher'), [], 'subject match must be an exact -eq $publisher');
});

psTest('SEC-12 -Unregister runs before the executable existence check and survives the PS Core relaunch', () => {
  const dump = identity();
  const core = dump.ifs.find((node) => node.topLevel && node.condition.includes('PSEdition'));
  assert.ok(core, 'PowerShell Core relaunch branch missing');
  const nested = dump.ifs.find((node) => !node.topLevel && node.condition === '$Unregister' && node.line > core.line && node.endLine < core.endLine);
  assert.ok(nested, 'relaunch must branch on $Unregister');
  assert.equal(within(dump.commands, nested.line, nested.endLine).some((command) => command.elements.includes('-Unregister')), true, 'Windows PowerShell relaunch must forward -Unregister');
  const block = unregisterBlock(dump);
  const existenceCheck = dump.ifs.find((node) => node.topLevel && node.condition === '-not (Test-Path -LiteralPath $ExecutablePath)');
  assert.ok(block && existenceCheck, 'unregister branch and executable check must both exist');
  assert.ok(block.endLine < existenceCheck.line, 'unregister must not require the executable to exist');
});

psTest('SEC-12 created certificate is scoped: CurrentUser only, code-signing, short validity, distinctive name', () => {
  const dump = identity();
  assert.deepEqual([...dump.commands, ...dump.strings].filter((node) => node.text.toLowerCase().includes('localmachine')).length, 0, 'no LocalMachine store');
  assert.deepEqual(dump.strings.filter((node) => /^cert:\\[a-z]+\\root$/i.test(node.value)).length, 0, 'never the Root store');
  const creations = dump.commands.filter((command) => command.name === 'New-SelfSignedCertificate');
  assert.equal(creations.length, 1);
  const creation = creations[0];
  assert.equal(argumentOf(creation, 'CertStoreLocation'), 'Cert:\\CurrentUser\\My');
  assert.equal(argumentOf(creation, 'KeyUsage'), 'DigitalSignature');
  assert.equal(argumentOf(creation, 'FriendlyName'), "'JasonShell notification development identity'");
  assert.equal(argumentOf(creation, 'TextExtension'), "@('2.5.29.37={text}1.3.6.1.5.5.7.3.3')", 'code-signing EKU only');
  const publisher = dump.assignments.find((node) => node.left === '$publisher');
  assert.equal(unquote(publisher?.right ?? ''), 'CN=JasonShell Dev');
  const notAfter = /^\(Get-Date\)\.Add(Days|Months)\((\d+)\)$/.exec(argumentOf(creation, 'NotAfter') ?? '');
  assert.ok(notAfter, 'certificate must set an explicit -NotAfter (default is 1 year)');
  const days = notAfter[1] === 'Days' ? Number(notAfter[2]) : Number(notAfter[2]) * 31;
  assert.ok(days <= 93, `validity must be <= ~90 days, got ${days}`);
});

/** Structural check on a dump: the reused $certificate is filtered by NotAfter and by exact Subject. */
export function certReuseProblems(dump) {
  const creation = dump.commands.find((command) => command.name === 'New-SelfSignedCertificate');
  const reuse = dump.assignments.find((node) => node.left === '$certificate' && (!creation || node.line < creation.line));
  if (!reuse) return ['no reuse assignment of $certificate before New-SelfSignedCertificate'];
  const ranges = [reuse];
  for (const [, variable] of reuse.right.matchAll(/\$(\w+)/g)) {
    const source = dump.assignments.find((node) => node.left === `$${variable}` && node.line < reuse.line);
    if (source && variable !== 'certificate' && variable !== '_') ranges.push(source);
  }
  const ops = (range, left) => dump.binary.filter((node) => node.left === left && node.line >= range.line && node.endLine <= range.endLine);
  const problems = [];
  if (!ops(reuse, '$_.NotAfter').some((node) => node.operator === 'Igt' && node.right === '(Get-Date)')) problems.push('reused $certificate assignment is not filtered by NotAfter -gt (Get-Date)');
  if (!ranges.some((range) => ops(range, '$_.Subject').some((node) => EQ_OPERATORS.has(node.operator) && node.right === '$publisher'))) problems.push('reused certificate is not matched by exact Subject -eq $publisher');
  return problems;
}

psTest('SEC-12 existing-certificate reuse ignores expired certificates', () => {
  assert.deepEqual(certReuseProblems(identity()), []);
});

function dumpScriptSource(source) {
  const dir = mkdtempSync(path.join(tmpdir(), 'jasonshell-ps-'));
  try {
    const file = path.join(dir, 'sample.ps1');
    writeFileSync(file, source);
    return dumpPowerShellFile(file);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

psTest('SEC-12 cert reuse guard accepts both pipeline shapes and rejects missing NotAfter/Subject filters', () => {
  const create = '$certificate = New-SelfSignedCertificate -Subject $publisher\n';
  const direct = `$certificate = Get-ChildItem Cert:\\CurrentUser\\My |\n  Where-Object { $_.Subject -eq $publisher -and $_.NotAfter -gt (Get-Date) } |\n  Select-Object -First 1\nif (-not $certificate) {\n  ${create}}\n`;
  const indirect = `$m = @(Get-ChildItem Cert:\\CurrentUser\\My |\n  Where-Object { $_.Subject -eq $publisher })\n$certificate = $m | Where-Object { $_.NotAfter -gt (Get-Date) } | Select-Object -First 1\nif (-not $certificate) {\n  ${create}}\n`;
  assert.deepEqual(certReuseProblems(dumpScriptSource(direct)), []);
  assert.deepEqual(certReuseProblems(dumpScriptSource(indirect)), []);
  assert.equal(certReuseProblems(dumpScriptSource(direct.replace(' -and $_.NotAfter -gt (Get-Date)', ''))).length, 1);
  assert.equal(certReuseProblems(dumpScriptSource(indirect.replace(' | Where-Object { $_.NotAfter -gt (Get-Date) }', ''))).length, 1);
  assert.equal(certReuseProblems(dumpScriptSource(indirect.replace('$_.Subject -eq $publisher', '$_.Subject -like "*Dev*"'))).length, 1);
  assert.equal(certReuseProblems(dumpScriptSource(create)).length, 1);
  const lateFilter = `$certificate = Get-ChildItem Cert:\\CurrentUser\\My | Where-Object { $_.Subject -eq $publisher } | Select-Object -First 1\n${create}$x | Where-Object { $_.NotAfter -gt (Get-Date) }\n`;
  assert.equal(certReuseProblems(dumpScriptSource(lateFilter)).length, 1);
});

psTest('SEC-12 -Unregister verifies the package is gone and exits non-zero on failure', () => {
  const dump = identity();
  const block = unregisterBlock(dump);
  assert.ok(block, 'top-level if ($Unregister) block not found');
  const inside = within(dump.commands, block.line, block.endLine);
  const removeAt = inside.find((command) => command.name === 'Remove-AppxPackage')?.line;
  const verifyAt = inside.find((command) => command.name === 'Get-AppxPackage' && command.elements.join(' ').includes('$packageName') && command.line > removeAt)?.line;
  assert.ok(removeAt && verifyAt, 'must re-query Get-AppxPackage after Remove-AppxPackage');
  assert.deepEqual(within(dump.exits, block.line, block.endLine).map((node) => node.code), ['1', '0'], 'failure exit (non-zero) precedes the success exit');
});

// ---------------------------------------------------------------------------
// SEC-15 / BLD-05: Cargo.lock resolves wry to the vendored path package.
// ---------------------------------------------------------------------------

export function wryLockProblems(lockText, vendoredVersion) {
  const blocks = `\n${lockText.replace(/\r\n/g, '\n')}`.split(/\n\[\[package\]\]\n/).slice(1);
  const wry = blocks.filter((block) => /^name = "wry"$/m.test(block));
  const problems = [];
  if (wry.length !== 1) problems.push(`expected exactly one wry package, found ${wry.length}`);
  for (const block of wry) {
    const version = block.match(/^version = "([^"]+)"$/m)?.[1];
    if (version !== vendoredVersion) problems.push(`wry version ${version} != vendored ${vendoredVersion}`);
    if (/^source = /m.test(block)) problems.push('wry has a source (registry/git) instead of being a path package');
  }
  return problems;
}

export function wryPatchProblems(cargoToml) {
  const section = cargoToml.replace(/\r\n/g, '\n').match(/^\[patch\.crates-io\]\n([\s\S]*?)(?=^\[|(?![\s\S]))/m)?.[1] ?? '';
  return /^wry\s*=\s*\{\s*path\s*=\s*"vendor\/wry"\s*\}\s*$/m.test(section) ? [] : ['[patch.crates-io] wry = { path = "vendor/wry" } missing'];
}

function vendoredWryVersion() {
  const cargo = readRepoFileLf('src-tauri/vendor/wry/Cargo.toml');
  const version = cargo.match(/^\[package\][\s\S]*?^version = "([^"]+)"/m)?.[1];
  assert.ok(version, 'vendored wry version');
  return version;
}

test('SEC-15 real Cargo.lock resolves wry to the vendored path package', () => {
  assert.deepEqual(wryLockProblems(readRepoFileLf('src-tauri/Cargo.lock'), vendoredWryVersion()), []);
});

test('SEC-15 real Cargo.toml patches wry to vendor/wry', () => {
  assert.deepEqual(wryPatchProblems(readRepoFileLf('src-tauri/Cargo.toml')), []);
});

test('SEC-15 guard parsers reject mutated inputs', () => {
  const good = '[[package]]\nname = "wry"\nversion = "0.54.4"\ndependencies = [\n "a",\n]\n\n[[package]]\nname = "zzz"\nversion = "1.0.0"\n';
  assert.deepEqual(wryLockProblems(good, '0.54.4'), []);
  assert.deepEqual(wryLockProblems(good.replace(/\n/g, '\r\n'), '0.54.4'), []);
  const registry = good.replace('version = "0.54.4"\n', 'version = "0.54.4"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "x"\n');
  assert.match(wryLockProblems(registry, '0.54.4').join(), /source/);
  assert.match(wryLockProblems(good, '0.54.5').join(), /version 0\.54\.4 != vendored 0\.54\.5/);
  const duplicate = `${good}\n[[package]]\nname = "wry"\nversion = "0.50.0"\nsource = "registry+x"\n`;
  assert.match(wryLockProblems(duplicate, '0.54.4').join(), /exactly one/);
  assert.match(wryLockProblems('[[package]]\nname = "other"\nversion = "1.0.0"\n', '0.54.4').join(), /exactly one/);
  assert.deepEqual(wryPatchProblems('[patch.crates-io]\nwry = { path = "vendor/wry" }\n\n[profile.release]\n'), []);
  assert.deepEqual(wryPatchProblems('[patch.crates-io]\nwry = { path = "vendor/wry" }'), []);
  assert.equal(wryPatchProblems('[patch.crates-io]\n# wry = { path = "vendor/wry" }\n[profile.release]\n').length, 1);
  assert.equal(wryPatchProblems('[dependencies]\nwry = { path = "vendor/wry" }\n').length, 1);
  assert.equal(wryPatchProblems('[patch.crates-io]\nwry = { path = "elsewhere" }\n').length, 1);
});

// ---------------------------------------------------------------------------
// SEC-11 (manifest only): embedded Windows application manifest, parsed as real XML.
// build.rs embedding it through WindowsAttributes::app_manifest is pinned by the syn guard
// `build_script_embeds_the_application_manifest` in src-tauri/src/security_guard_tests.rs.
// ---------------------------------------------------------------------------

const SETTINGS_2016 = 'http://schemas.microsoft.com/SMI/2016/WindowsSettings';
const manifestDocument = () => new JSDOM(readRepoFileLf('src-tauri/windows/app.manifest'), { contentType: 'application/xml' }).window.document;
const elementsNamed = (doc, name) => [...doc.getElementsByTagName(name)];
const onlyElement = (doc, name) => {
  const found = elementsNamed(doc, name);
  assert.equal(found.length, 1, `exactly one <${name}>`);
  return found[0];
};

test('SEC-11 manifest is well-formed XML with an assembly root', () => {
  const doc = manifestDocument(); // throws on malformed XML
  assert.equal(doc.documentElement.localName, 'assembly');
  assert.equal(doc.documentElement.getAttribute('manifestVersion'), '1.0');
});

test('SEC-11 manifest keeps Common-Controls v6 dependency', () => {
  const identities = elementsNamed(manifestDocument(), 'assemblyIdentity').filter((node) => node.getAttribute('name') === 'Microsoft.Windows.Common-Controls');
  assert.equal(identities.length, 1);
  assert.equal(identities[0].getAttribute('version'), '6.0.0.0');
  assert.equal(identities[0].getAttribute('publicKeyToken'), '6595b64144ccf1df');
});

test('SEC-11 manifest declares Windows 10/11 supportedOS', () => {
  const ids = new Set(elementsNamed(manifestDocument(), 'supportedOS').map((node) => node.getAttribute('Id').toLowerCase()));
  assert.equal(ids.has('{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}'), true);
});

test('SEC-11 manifest declares PerMonitorV2 DPI awareness with fallback', () => {
  const doc = manifestDocument();
  const awareness = onlyElement(doc, 'dpiAwareness');
  assert.equal(awareness.namespaceURI, SETTINGS_2016, 'dpiAwareness lives in the 2016 windowsSettings namespace');
  assert.equal(new Set(['PerMonitorV2', 'PerMonitorV2, PerMonitor', 'PerMonitorV2,PerMonitor']).has(awareness.textContent.trim()), true);
  assert.equal(new Set(['true/pm', 'true']).has(onlyElement(doc, 'dpiAware').textContent.trim()), true);
});

test('SEC-11 manifest enables longPathAware and runs asInvoker without UI access', () => {
  const doc = manifestDocument();
  const longPath = onlyElement(doc, 'longPathAware');
  assert.equal(longPath.namespaceURI, SETTINGS_2016);
  assert.equal(longPath.textContent.trim(), 'true');
  const execution = onlyElement(doc, 'requestedExecutionLevel');
  assert.equal(execution.getAttribute('level'), 'asInvoker');
  assert.equal(execution.getAttribute('uiAccess'), 'false');
});
