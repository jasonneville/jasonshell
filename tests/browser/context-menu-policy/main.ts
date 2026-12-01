import { mount } from 'svelte';
import '../../../src/app.css';
import StackMarkdownPreview from '../../../src/components/StackMarkdownPreview.svelte';
import { shouldSuppressNativeContextMenu } from '../../../src/lib/contextMenuPolicy';

// Mirrors App.svelte: window-level handler that preventDefaults only when the policy says so.
window.addEventListener('contextmenu', (event) => {
  if (shouldSuppressNativeContextMenu(event)) event.preventDefault();
});

// A component-owned custom menu: prevents default itself, before the window handler runs.
document.querySelector('#own')!.addEventListener('contextmenu', (event) => event.preventDefault());

mount(StackMarkdownPreview, { target: document.querySelector('#preview-host')!, props: { source: ['# Heading words', 'First paragraph words here.', 'Second paragraph.'].join('\n\n') } });

// Observer registered after App's handler: records the final defaultPrevented per target id.
const log: Record<string, boolean> = {};
window.addEventListener('contextmenu', (event) => {
  const target = event.target as Element;
  log[target.id || target.tagName] = event.defaultPrevented;
});
(window as unknown as { __ctxLog: Record<string, boolean> }).__ctxLog = log;
document.documentElement.dataset.ready = 'true';
