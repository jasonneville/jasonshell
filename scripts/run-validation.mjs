import { spawn as nodeSpawn } from 'node:child_process';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

// cmd files need a command interpreter on Windows; explicit Node stages do not.
const npmCommand = process.platform === 'win32' ? (process.env.ComSpec || 'cmd.exe') : 'npm';
const npmStage = (name, extra = {}) => ({
  name,
  command: npmCommand,
  args: process.platform === 'win32' ? ['/d', '/s', '/c', `npm run ${name}`] : ['run', name],
  ...extra,
});

// Same gates as CI (.github/workflows/windows-ci.yml). `fast` stages make up `npm run validate:fast`
// (no bundling, no cargo build, no browser): the pre-push loop. `advisory` stages report but do not fail the
// aggregate (none today: clippy's deny set is clean and blocking). The RAM suite is blocking:
// its one known defect is an expected-fail test that flips when production is fixed.
export const VALIDATION_STAGES = [
  npmStage('check', { fast: true }),
  npmStage('docs:check', { fast: true }),
  npmStage('cargo:fmt', { fast: true }),
  npmStage('build'),
  npmStage('test:component', { fast: true }),
  npmStage('test:node', { fast: true }),
  npmStage('test:browser'),
  npmStage('test:ram'),
  npmStage('cargo:clippy'),
  npmStage('cargo:test'),
];

export const FAST_STAGE_NAMES = VALIDATION_STAGES.filter((stage) => stage.fast).map((stage) => stage.name);

export function selectStages(stages, { fast = false } = {}) {
  return fast ? stages.filter((stage) => stage.fast) : stages;
}

export async function runValidation({ spawn = nodeSpawn, stages = VALIDATION_STAGES, log = console.log, now = Date.now } = {}) {
  const results = [];
  for (const stage of stages) {
    log(`\n=== ${stage.name}${stage.advisory ? ' (advisory)' : ''} ===`);
    const startedAt = now();
    const result = await new Promise((resolveResult) => {
      const fail = (error) => resolveResult({ name: stage.name, exitCode: 1, error: String(error) });
      try {
        const child = spawn(stage.command, stage.args, { stdio: 'inherit', shell: false });
        child.once('error', fail);
        child.once('close', (code, signal) => resolveResult({
          name: stage.name, exitCode: signal || code !== 0 ? 1 : 0,
          ...(signal ? { signal } : {}), ...(code !== null ? { code } : {})
        }));
      } catch (error) { fail(error); }
    });
    // A spawn error/throw means the gate could not run at all: never advisory.
    result.advisory = stage.advisory === true && !result.error;
    result.durationMs = now() - startedAt;
    results.push(result);
    log(`${result.name}: ${result.exitCode === 0 ? 'PASS' : 'FAIL'}${result.error ? ` (${result.error})` : result.signal ? ` (signal ${result.signal})` : ` (exit ${result.code})`} in ${(result.durationMs / 1000).toFixed(1)}s`);
  }
  log('\nValidation summary');
  for (const result of results) log(`${result.name}: ${result.exitCode === 0 ? 'PASS' : result.advisory ? 'FAIL (advisory)' : 'FAIL'}`);
  return { results, exitCode: results.some((result) => result.exitCode !== 0 && !result.advisory) ? 1 : 0 };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const stages = selectStages(VALIDATION_STAGES, { fast: process.argv.includes('--fast') });
  process.exitCode = (await runValidation({ stages })).exitCode;
}
