import { mkdir, writeFile } from 'node:fs/promises';
import { connectPage, press } from '../custom-themes/cdp.mjs';

const ctrlE = async (page) => { for (const type of ['keyDown', 'keyUp']) await page.send('Input.dispatchKeyEvent', { type, key: 'e', code: 'KeyE', windowsVirtualKeyCode: 69, modifiers: 2 }); };
const base = process.argv[2] ?? 'http://127.0.0.1:5199';
const output = 'test-results/ui-audit-escape';
await mkdir(output, { recursive: true });
const rows = [];
for (const [surface, label, hide, width, height, ready] of [
  ['calendar-panel', 'Close calendar', 'hide_calendar_panel', 360, 440, 'button[aria-label="Close calendar"]'],
  ['command-panel', 'Close quick commands', 'hide_command_panel', 840, 600, '.command-list-state']
]) {
  const page = await connectPage('http://127.0.0.1:9295', 'about:blank');
  try {
    await page.send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
    await page.send('Page.navigate', { url: `${base}/tests/browser/ui-audit/index.html?surface=${surface}` });
    await page.send('Page.bringToFront');
    await page.wait('window.audit');
    await page.wait(`document.querySelector(${JSON.stringify(ready)})`);
    await press(page, 'Tab');
    const focus = await page.evaluate('document.activeElement.outerHTML.slice(0, 240)');
    const { data } = await page.send('Page.captureScreenshot', { format: 'png' });
    await writeFile(`${output}/${surface}.png`, Buffer.from(data, 'base64'));
    await page.evaluate('window.audit.calls.length = 0');
    await press(page, 'Escape');
    const escape = await page.evaluate('window.audit.calls.slice()');
    await page.evaluate(`document.querySelector(${JSON.stringify(`button[aria-label="${label}"]`)}).click()`);
    const click = await page.evaluate(`window.audit.calls.slice(${escape.length})`);
    rows.push({ surface, focus, escape, click, expected: [hide], missing: await page.evaluate('window.audit.missing()') });
  } finally { await page.close(); }
}
// Escape layering (Phase 3): with a command selected, Ctrl+E opens the editor; a clean Esc closes it (no hide); only the
// next Esc on the idle panel hides. A dirty Esc opens the unsaved dialog and Esc again keeps editing: still no hide.
{
  const page = await connectPage('http://127.0.0.1:9295', 'about:blank');
  try {
    await page.send('Emulation.setDeviceMetricsOverride', { width: 840, height: 600, deviceScaleFactor: 1, mobile: false });
    await page.send('Page.navigate', { url: `${base}/tests/browser/ui-audit/index.html?surface=command-panel&commands` });
    await page.send('Page.bringToFront');
    await page.wait('window.audit');
    const row = `document.querySelector('[data-command-id="interactive"] .command-select')`;
    await page.wait(row);
    await page.evaluate(`${row}.focus()`);
    const hidden = () => page.evaluate(`window.audit.calls.filter(call => call === 'hide_command_panel').length`);
    const labelFocused = () => page.evaluate(`document.activeElement?.matches('input') && document.activeElement.closest('#command-panel-edit') !== null`);
    await page.evaluate('window.audit.calls.length = 0');
    await press(page, ' ');
    await ctrlE(page);
    await page.wait(`document.querySelector('#command-panel-edit')`);
    const layers = { editorFocus: await labelFocused() };
    await press(page, 'Escape');
    await page.wait(`document.querySelector('#command-panel-output') && !document.querySelector('#command-panel-edit')`);
    layers.afterCleanEscape = { hides: await hidden(), focusRow: await page.evaluate(`${row} === document.activeElement`) };
    await ctrlE(page);
    await page.wait(`document.querySelector('#command-panel-edit')`);
    await page.send('Input.insertText', { text: ' dirty' });
    await press(page, 'Escape');
    await page.wait(`document.querySelector('[role=alertdialog]')`);
    layers.dialog = { hides: await hidden(), focus: await page.evaluate(`document.activeElement.textContent.trim()`) };
    await press(page, 'Escape');
    await page.wait(`!document.querySelector('[role=alertdialog]')`);
    layers.afterDialogEscape = { hides: await hidden(), editorOpen: await page.evaluate(`Boolean(document.querySelector('#command-panel-edit'))` ) };
    rows.push({ surface: 'command-panel-layers', layers, expected: { editorFocus: true, afterCleanEscape: { hides: 0, focusRow: true }, dialog: { hides: 0, focus: 'Keep editing' }, afterDialogEscape: { hides: 0, editorOpen: true } } });
  } finally { await page.close(); }
}
await writeFile(`${output}/report.json`, JSON.stringify(rows, null, 2));
console.log(rows);
if (rows.some(row => row.layers ? JSON.stringify(row.layers) !== JSON.stringify(row.expected) : row.missing.length || [row.escape, row.click].some(actual => JSON.stringify(actual) !== JSON.stringify(row.expected)))) process.exitCode = 1;
