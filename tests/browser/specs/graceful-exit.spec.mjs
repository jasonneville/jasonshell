import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Isolated Settings exit and Escape handling with mocked native IPC (production Settings/Stack surfaces),
// plus theme selection through the Rust-owned store (compare-and-swap, first-paint cache written only from
// confirmed state). The Control Plane window and the cross-document selection authority no longer exist.
useBrowser();

const themeKey = 'jasonshell.themes.v1';

test('Settings exit, Escape handling and Rust-owned theme selection', async () => {
  await withFixture('graceful-exit', 'settings-exit', {}, async ({ newPage, base }) => {
    const settings = await newPage();
    const evaluate = (page, source) => page.evaluate(source);
    const wait = (page, source) => page.waitForFunction(source, undefined, { timeout: 10_000 });
    const click = (page, name, scope = 'document') => evaluate(page, `(()=>{const b=[...${scope}.querySelectorAll('button')].find(x=>(x.getAttribute('aria-label')||x.textContent).trim()===${JSON.stringify(name)});if(!b)throw Error('Missing '+${JSON.stringify(name)});b.focus();b.click()})()`);
    const selectTheme = async (page, label) => {
      await evaluate(page, `document.querySelector('[role="combobox"][aria-label="Theme"]').click()`);
      await evaluate(page, `document.querySelector('[role="option"][data-label=${JSON.stringify(label)}]').click()`);
    };
    const requests = () => evaluate(settings, 'exitFixture.ledger.filter(x=>x.command.includes("shell_exit") || x.command==="get_shell_shutdown_status")');

    await settings.goto(base);
    await wait(settings, '!!window.exitFixture && !!document.querySelector(".theme-editor")');
    assert.equal(await evaluate(settings, `localStorage.getItem("${themeKey}")`), null, 'nothing is cached before Rust confirms a change');
    await selectTheme(settings, 'Base Light');
    await wait(settings, `JSON.parse(localStorage.getItem("${themeKey}")||"null")?.selectedId==="base-light"`);
    assert.equal(await evaluate(settings, 'document.documentElement.dataset.theme'), 'base-light');

    await click(settings, 'Create copy');
    const name = 'document.querySelector(".theme-name input")';
    await evaluate(settings, `(()=>{const e=${name};e.value='Unsaved browser draft';e.dispatchEvent(new Event('input',{bubbles:true}));})()`);
    await click(settings, 'Exit JasonShell');
    await wait(settings, 'document.activeElement?.textContent.trim()==="Cancel"');
    assert.deepEqual(await requests(), []);
    await settings.keyboard.press('Escape');
    await wait(settings, '!document.querySelector("[role=alertdialog]") && document.activeElement?.textContent.trim()==="Exit JasonShell"');
    await evaluate(settings, `document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',code:'Escape',repeat:true,bubbles:true,cancelable:true}))`);
    assert.equal(await evaluate(settings, 'exitFixture.ledger.some(x=>x.command==="hide_settings_panel")'), false);
    assert.equal(await evaluate(settings, `${name}.value`), 'Unsaved browser draft');
    assert.deepEqual(await requests(), []);

    const stored = await evaluate(settings, `localStorage.getItem("${themeKey}")`);
    await click(settings, 'Exit JasonShell');
    const dialog = 'document.querySelector("[role=alertdialog]")';
    await wait(settings, `!!${dialog}`);
    await click(settings, 'Cancel', dialog);
    await wait(settings, `!${dialog}`);
    assert.equal(await evaluate(settings, `${name}.value`), 'Unsaved browser draft');
    await click(settings, 'Exit JasonShell');
    await wait(settings, `!!${dialog}`);
    assert.match(await evaluate(settings, `${dialog}.textContent`), /unsaved[^.]*\b(lost|discarded)\b/i);
    await evaluate(settings, `(()=>{const b=[...${dialog}.querySelectorAll('button')].find(x=>/exit/i.test(x.textContent));b.click();b.click();})()`);
    await wait(settings, '/exiting jasonshell/i.test(document.body.textContent)');
    assert.equal(await evaluate(settings, 'document.body.textContent.includes("Discard theme draft?")'), false);
    assert.deepEqual(await requests(), [{ command: 'request_shell_exit', args: {} }]);
    assert.equal(await evaluate(settings, `localStorage.getItem("${themeKey}")`), stored);
  });
});
