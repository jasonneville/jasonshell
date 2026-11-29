import assert from 'node:assert/strict';
import test from 'node:test';
import { click, input } from '../custom-themes/cdp.mjs';
import { legacyCdp, useBrowser, withFixture } from '../support/harness.mjs';

// Theme editor "Locate": the owner flashes one token through the real BroadcastChannel preview path; a second
// renderer must see the highlight then the real draft, and Save afterwards must persist the real color.
useBrowser();

const MAGENTA = 'rgb(255, 0, 255)';
const LIME = 'rgb(0, 255, 102)';
const DRAFT = 'rgb(18, 52, 86)';

test('Locate Accent highlights a second renderer, restores the draft, and Save persists the real color', { timeout: 120_000 }, async () => {
  await withFixture('custom-themes', 'locate', { failOnPageError: false }, async ({ context, base, page: first, newPage }) => {
    async function open(surface, reuse) {
      const playwrightPage = reuse ? await newPage() : first;
      const result = await legacyCdp(context, playwrightPage);
      await playwrightPage.goto(`${base}?surface=${surface}`);
      await result.wait('!!window.themeFixture');
      return result;
    }
    const owner = await open('settings', false);
    await owner.evaluate('localStorage.clear(); location.reload()');
    await owner.wait('!!window.themeFixture');
    const observer = await open('observer', true);
    const original = await observer.evaluate('themeFixture.snapshot().accent');

    await click(owner, 'Create copy');
    await owner.wait(`!!document.querySelector('input[aria-label="Accent hex"]')`);
    await input(owner, 'Theme name', 'Locate journey');
    await input(owner, 'Accent hex', '#123456');
    await observer.wait(`themeFixture.snapshot().accent === ${JSON.stringify(DRAFT)}`);

    await observer.evaluate(`(() => { window.__accents = []; window.__sampler = setInterval(() => { const a = themeFixture.snapshot().accent; const l = window.__accents; if (l[l.length - 1] !== a) l.push(a); }, 20); })()`);
    await owner.evaluate(`document.querySelector('button[aria-label="Locate Accent"]').click()`);
    assert.equal(await owner.evaluate(`document.querySelector('button[aria-label="Locate Accent"]').getAttribute('aria-pressed')`), 'true');
    await observer.wait(`window.__accents.includes(${JSON.stringify(MAGENTA)})`);
    await observer.wait(`window.__accents.includes(${JSON.stringify(LIME)})`, 5000);
    // The pulse ends on the real draft, and the owner's own appearance never kept the highlight.
    await observer.wait(`themeFixture.snapshot().accent === ${JSON.stringify(DRAFT)} && window.__accents.length >= 3`, 8000);
    await owner.wait(`themeFixture.snapshot().accent === ${JSON.stringify(DRAFT)}`);
    await owner.wait(`document.querySelector('button[aria-label="Locate Accent"]').getAttribute('aria-pressed') === 'false'`);
    assert.equal(await owner.evaluate(`document.querySelector('input[aria-label="Accent hex"]').value.toLowerCase()`), '#123456');
    assert.equal((await owner.evaluate('themeFixture.snapshot().saved')), null, 'flash writes nothing');

    // Save while a flash is running: the persisted color is the real draft, never the highlight.
    await owner.evaluate(`document.querySelector('button[aria-label="Locate Accent"]').click()`);
    await observer.wait(`[${JSON.stringify(MAGENTA)}, ${JSON.stringify(LIME)}].includes(themeFixture.snapshot().accent)`, 5000);
    await click(owner, 'Save & apply');
    await owner.wait(`!!themeFixture.snapshot().saved`);
    const saved = JSON.parse(await owner.evaluate('themeFixture.snapshot().saved'));
    const theme = saved.customThemes.find(item => item.label === 'Locate journey');
    assert.ok(theme, 'theme saved');
    assert.match(theme.palette['--js-color-accent'], /^#123456(?:ff)?$/i);
    assert.doesNotMatch(JSON.stringify(saved), /#ff00ff|#00ff66/i);
    await observer.wait(`themeFixture.snapshot().accent === ${JSON.stringify(DRAFT)}`, 5000);
    const after = await observer.evaluate('new Promise(r => setTimeout(r, 1200)).then(() => themeFixture.snapshot().accent)');
    assert.equal(after, DRAFT, 'no highlight resurfaces after Save closes the editor');
    assert.notEqual(DRAFT, original);
    await observer.evaluate('clearInterval(window.__sampler)');
  });
});
