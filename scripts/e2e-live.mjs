// `npm run test:e2e:live -- --exe <path\to\jason-shell.exe> [--port N] [--journey shell-boots]`
// OPT-IN, HUMAN-CONSENT ONLY. Launches the given executable with a WebView2 remote-debugging port (random free port
// unless --port), drives golden journeys with Playwright connectOverCDP, then exits it gracefully (force-kill of its
// own pid as fallback). NOT ISOLATED: it uses your REAL profile. Requires JASONSHELL_LIVE_E2E_CONSENT=I_UNDERSTAND and
// JASONSHELL_LIVE_E2E_REAL_PROFILE=I_UNDERSTAND; refuses in CI or when a jason-shell.exe is already running.
import { fileURLToPath } from 'node:url';
import { GOLDEN_JOURNEYS, LiveE2eRefusal, realDeps, runLive } from './lib/liveE2e.mjs';

export function parseArgs(argv) {
  const options = { journeys: [] };
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--exe') options.exePath = argv[++i];
    else if (argv[i] === '--port') options.port = Number(argv[++i]);
    else if (argv[i] === '--journey') options.journeys.push(argv[++i]);
    else if (argv[i] === '--list') options.list = true;
    else throw new LiveE2eRefusal(`Unknown argument: ${argv[i]}`);
  }
  if (!options.journeys.length) delete options.journeys;
  return options;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  try {
    const options = parseArgs(process.argv.slice(2));
    if (options.list) {
      console.log(Object.keys(GOLDEN_JOURNEYS).join('\n'));
    } else {
      const results = await runLive(options, await realDeps());
      for (const result of results) console.log(`${result.ok ? 'PASS' : 'FAIL'} ${result.name}${result.error ? `: ${result.error}` : ''}`);
      process.exitCode = results.every((result) => result.ok) ? 0 : 1;
    }
  } catch (error) {
    console.error(error instanceof LiveE2eRefusal ? `REFUSED: ${error.message}` : error);
    process.exitCode = error instanceof LiveE2eRefusal ? 2 : 1;
  }
}
