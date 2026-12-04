// Shared Playwright browser launcher for tests/browser specs (headless system Edge/Chrome, no browser download).
// Selection order: JASONSHELL_BROWSER_PATH (executable), JASONSHELL_BROWSER_CHANNEL, msedge, chrome, then
// well-known executable paths. Override examples (PowerShell):
//   $env:JASONSHELL_BROWSER_CHANNEL = 'chrome'
//   $env:JASONSHELL_BROWSER_PATH = 'C:\Program Files\Google\Chrome\Application\chrome.exe'
import { existsSync, mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright-core';

export const REPO_ROOT = fileURLToPath(new URL('../../../', import.meta.url));
export const RESULTS_DIR = join(REPO_ROOT, 'test-results', 'browser');

const FALLBACK_PATHS = [
  'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe',
  'C:/Program Files/Microsoft/Edge/Application/msedge.exe',
  'C:/Program Files/Google/Chrome/Application/chrome.exe',
  '/usr/bin/google-chrome', '/usr/bin/chromium', '/usr/bin/chromium-browser',
];

/** Ordered launch candidates for an environment; pure so it can be unit-tested. */
export function browserCandidates(env = process.env, exists = existsSync) {
  const candidates = [];
  if (env.JASONSHELL_BROWSER_PATH) candidates.push({ executablePath: env.JASONSHELL_BROWSER_PATH, label: `path:${env.JASONSHELL_BROWSER_PATH}` });
  if (env.JASONSHELL_BROWSER_CHANNEL) candidates.push({ channel: env.JASONSHELL_BROWSER_CHANNEL, label: `channel:${env.JASONSHELL_BROWSER_CHANNEL}` });
  if (!env.JASONSHELL_BROWSER_PATH && !env.JASONSHELL_BROWSER_CHANNEL) {
    for (const channel of ['msedge', 'chrome']) candidates.push({ channel, label: `channel:${channel}` });
    for (const executablePath of FALLBACK_PATHS.filter((path) => exists(path))) candidates.push({ executablePath, label: `path:${executablePath}` });
  }
  return candidates;
}

// Always headless: a headed test browser leaks visible OS windows. `launcher` is injectable for tests.
export async function launchBrowser(options = {}, launcher = (launchOptions) => chromium.launch(launchOptions)) {
  const failures = [];
  for (const { label, ...target } of browserCandidates()) {
    try {
      const browser = await launcher({ ...target, ...options, headless: true });
      browser.label = label;
      return browser;
    } catch (error) {
      failures.push(`${label}: ${String(error.message).split('\n')[0]}`);
    }
  }
  throw new Error(`No system Chromium browser could be launched (Edge, then Chrome). Set JASONSHELL_BROWSER_PATH or JASONSHELL_BROWSER_CHANNEL.\n${failures.join('\n')}`);
}

export function resultsPath(...segments) {
  const path = join(RESULTS_DIR, ...segments);
  mkdirSync(join(path, '..'), { recursive: true });
  return path;
}
