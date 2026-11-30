import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { readRepoFile } from './support/repoSource.mjs';

// Behavior test for the blank-line separator in the embedded PowerShell prompt function (terminal.rs). The real
// function text is extracted, the git section is stubbed out, and Get-History / RawUI.CursorPosition are mocked.
// The startup script uses the `e escape, so PowerShell 7 (pwsh) is required; skipped when unavailable.
const pwshProbe = spawnSync('pwsh', ['-NoProfile', '-NonInteractive', '-Command', '$PSVersionTable.PSVersion.Major'], { encoding: 'utf8' });
const hasPwsh = pwshProbe.status === 0;

const terminal = readRepoFile('src-tauri/src/stack_popup/terminal.rs');
const start = terminal.indexOf('function prompt {');
const end = terminal.indexOf('"#', start);

const DRIVER = String.raw`
param([string]$PromptPath)
$f = Get-Content -Raw $PromptPath
$f = $f.Replace('$Host.UI.RawUI.CursorPosition', '$global:FakeCp')
$f = $f -replace '\$gitLine = \$null;.*?(Write-Host -NoNewline "\$\(\$executionContext)', '$gitLine = $null; $1'
Invoke-Expression $f
function Get-History { param($Count, $ErrorAction) if ($null -ne $global:H) { [pscustomobject]@{ Id = $global:H } } }
function Step($h, $cp, $si) {
  $global:H = $h; $global:FakeCp = $cp; $env:JASONSHELL_TERMINAL_SHELL_INTEGRATION = $si
  $o = (& { prompt } 6>&1 | ForEach-Object { "$_" }) -join ''
  $o -replace "` + '`e' + String.raw`", '<ESC>' -replace "` + '`a' + String.raw`", '<BEL>' -replace "` + '`r' + String.raw`", '\r' -replace "` + '`n' + String.raw`", '\n'
}
function Pt($x, $y) { [pscustomobject]@{ X = $x; Y = $y } }
$r = [ordered]@{}
$r.first = Step $null (Pt 0 5) '1'
$r.ran = Step 1 (Pt 0 5) '1'
$r.empty = Step 1 (Pt 0 5) '1'
$r.partial = Step 2 (Pt 7 9) '1'
$r.cls = Step 3 (Pt 0 0) '1'
$r.nocursor = Step 4 $null '1'
$r.off = Step 5 (Pt 0 3) '0'
$r | ConvertTo-Json -Compress
`;

let results;
function run() {
  if (results) return results;
  assert.ok(start >= 0 && end > start, 'prompt function raw string not found in terminal.rs');
  const dir = mkdtempSync(path.join(tmpdir(), 'jasonshell-gap-'));
  try {
    writeFileSync(path.join(dir, 'prompt.ps1'), terminal.slice(start, end));
    writeFileSync(path.join(dir, 'driver.ps1'), DRIVER);
    const out = spawnSync('pwsh', ['-NoProfile', '-NonInteractive', '-File', path.join(dir, 'driver.ps1'), '-PromptPath', path.join(dir, 'prompt.ps1')], { encoding: 'utf8' });
    assert.equal(out.status, 0, out.stderr || out.stdout);
    results = JSON.parse(out.stdout.trim().split('\n').pop());
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
  return results;
}

const MARKER_END = /^<ESC>\]133;D;0<BEL><ESC>\]133;CurrentDir;[^<]+<BEL>/;
const gapOf = (line) => {
  const m = MARKER_END.exec(line);
  assert.ok(m, `D/CurrentDir markers lead the prompt: ${line}`);
  const rest = line.slice(m[0].length);
  const a = rest.indexOf('<ESC>]133;A<BEL>');
  assert.ok(a >= 0, 'A marker present after the gap');
  return rest.slice(0, a);
};
const t = (name, fn) => test(name, { skip: hasPwsh ? false : 'pwsh (PowerShell 7) not available' }, fn);

t('first prompt has no blank line', () => assert.equal(gapOf(run().first), ''));
t('command ran at column 0 adds one newline before 133;A', () => assert.equal(gapOf(run().ran), '\\r\\n'));
t('empty Enter adds no blank line', () => assert.equal(gapOf(run().empty), ''));
t('output without trailing newline adds fresh-line plus blank line', () => assert.equal(gapOf(run().partial), '\\r\\n\\r\\n'));
t('cursor at 0,0 after clear adds no blank line', () => assert.equal(gapOf(run().cls), ''));
t('unavailable cursor falls back to one newline', () => assert.equal(gapOf(run().nocursor), '\\r\\n'));
t('integration off still separates and emits no markers', () => {
  const out = run().off;
  assert.ok(out.startsWith('\\r\\n'), out);
  assert.ok(!out.includes('133'), out);
});
