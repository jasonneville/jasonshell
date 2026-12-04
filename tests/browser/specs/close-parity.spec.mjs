import assert from 'node:assert/strict';
import { writeFile } from 'node:fs/promises';
import test from 'node:test';
import { hasFocusPaint } from '../close-parity/focus-paint.mjs';
import { resultsPath } from '../support/browser.mjs';
import { legacyCdp, press, useBrowser, withFixture } from '../support/harness.mjs';

// Close-button parity across the anchored panels (calendar, speech history, audio, tray) in three themes and
// two widths: keyboard focus paint, 24px target, tooltip, trailing edge/header alignment and exactly one
// original hide IPC for Space, click and Escape. Converted from the ad-hoc CDP runner; assertions unchanged.
useBrowser();

const panels = [
  ['calendar', 'Close calendar', 'hide_calendar_panel'],
  ['speech', 'Close speech history', 'hide_speech_history_panel'],
  ['audio', 'Close sound controls', 'hide_audio_panel'],
  ['tray', 'Close notification area icons', 'hide_tray_panel'],
];

for (const [theme, width] of [['dark', 440], ['light', 440], ['translucent', 440], ['dark', 280], ['light', 280], ['translucent', 280]]) {
  test(`close buttons match the calendar reference: ${theme} @ ${width}px`, async () => {
    const failures = [];
    const rows = [];
    const same = (id, property, actual, expected) => {
      if (JSON.stringify(actual) !== JSON.stringify(expected)) failures.push({ id, property, actual, expected });
    };
    await withFixture('close-parity', `${theme}-${width}`, { contextOptions: { viewport: { width, height: 540 }, deviceScaleFactor: width === 280 ? 1.25 : 1 } }, async ({ context, base, newPage }) => {
      let reference;
      for (const [panel, name, hide] of panels) {
        const id = `${panel}-${theme}-${width}`;
        const playwrightPage = await newPage();
        const page = await legacyCdp(context, playwrightPage);
        try {
          await playwrightPage.goto(`${base}index.html?panel=${panel}&theme=${theme}`);
          await page.wait("document.getElementById('app')");
          await page.evaluate("import('/tests/browser/close-parity/main.ts').then(() => true)");
          const selector = `button[aria-label="${name}"]`;
          const button = `document.querySelector(${JSON.stringify(selector)})`;
          await page.wait(`window.closeParityLedger && ${button}`);
          const measure = `(() => {
            const button = ${button}, r = button.getBoundingClientRect();
            const header = button.closest('header, .sound-panel-header');
            const h = header?.getBoundingClientRect();
            const headerStyle = header && getComputedStyle(header);
            const contentRight = h && h.right - parseFloat(headerStyle.borderRightWidth) - parseFloat(headerStyle.paddingRight);
            const style = getComputedStyle(button);
            return { icon: button.querySelector('svg path')?.getAttribute('d') ?? null,
              text: button.textContent.trim(), width: r.width, height: r.height,
              rightInset: h ? Math.round(contentRight - r.right) : null,
              centerOffset: h ? Math.round((r.top + r.bottom - h.top - h.bottom) / 2) : null,
              inViewport: r.left >= 0 && r.top >= 0 && r.right <= innerWidth && r.bottom <= innerHeight,
              focused: document.activeElement === button && button.matches(':focus-visible'),
              ring: [style.outlineStyle, style.outlineWidth, style.outlineColor, style.boxShadow],
              chrome: [style.backgroundColor, style.borderTopColor, style.borderRadius, style.color],
              overlay: getComputedStyle(document.documentElement).getPropertyValue('--js-color-surface-overlay').trim() };
          })()`;
          const idle = await page.evaluate(measure);
          for (let index = 0; index < 30 && !await page.evaluate(`${button} === document.activeElement`); index++) await press(playwrightPage, 'Tab');
          // Measure the final focus paint, not a frame partway through its CSS transition.
          await page.evaluate(`(async () => {
            const target = ${button};
            getComputedStyle(target).boxShadow;
            await Promise.allSettled(target.getAnimations().filter(animation => Number.isFinite(animation.effect?.getComputedTiming().endTime)).map(animation => animation.finished));
          })()`);
          const focused = await page.evaluate(measure);
          const screenshot = (phase) => playwrightPage.screenshot({ path: resultsPath('close-parity', `${id}-${phase}.png`) });
          await screenshot('focus');
          same(id, 'keyboard focus', focused.focused, true);
          same(id, 'painted focus change', hasFocusPaint(focused.ring) && JSON.stringify(idle.ring) !== JSON.stringify(focused.ring), true);
          same(id, 'minimum 24 CSS px', idle.width >= 24 && idle.height >= 24, true);
          same(id, 'viewport fit', focused.inViewport, true);
          const tooltip = `Array.from(document.querySelectorAll('[role=tooltip]')).some(node => node.textContent.trim() === ${JSON.stringify(name)} && node.getBoundingClientRect().height > 0 && getComputedStyle(node).visibility === 'visible')`;
          const point = await page.evaluate(`(() => { const r = ${button}.getBoundingClientRect(); return { x: r.left+r.width/2, y: r.top+r.height/2 }; })()`);
          await playwrightPage.mouse.move(point.x, point.y);
          const tooltipVisible = await page.wait(tooltip, 1300).then(() => true, () => false);
          same(id, 'visible named tooltip', tooltipVisible, true);
          if (tooltipVisible) await screenshot('tooltip');
          if (panel === 'calendar') reference = { idle, focused };
          same(id, 'icon only', idle.text, '');
          if (reference) {
            same(id, 'Calendar Material icon', idle.icon, reference.idle.icon);
            // Subpixel layout at fractional device scale differs by <= 0.002px between sizes; compare within 0.01px.
            same(id, 'Calendar width/height', Math.abs(idle.width - reference.idle.width) < 0.01 && Math.abs(idle.height - reference.idle.height) < 0.01, true);
            same(id, 'Calendar resting chrome', idle.chrome, reference.idle.chrome);
            same(id, 'Calendar focus style', focused.ring, reference.focused.ring);
          }
          same(id, 'trailing edge', idle.rightInset, 0);
          same(id, 'header alignment', Math.abs(idle.centerOffset ?? Infinity) <= 1, true);
          const actions = {};
          for (const action of ['space', 'click', 'escape']) {
            await page.evaluate('window.closeParityLedger.length = 0; window.closeParityRelays.length = 0');
            if (action === 'click') await playwrightPage.mouse.click(point.x, point.y);
            else await press(playwrightPage, action === 'space' ? ' ' : 'Escape');
            actions[action] = await page.evaluate('window.closeParityLedger.slice()');
            same(id, `${action} original IPC once`, actions[action], [hide]);
            // Only the tray panel relays: a pointer press inside it pins the hover preview before the close runs.
            same(id, `${action} relays`, await page.evaluate('window.closeParityRelays.slice()'), panel === 'tray' && action === 'click' ? ['tray-panel:hover:pin'] : []);
          }
          rows.push({ id, idle, focused, tooltipVisible, actions });
        } catch (error) {
          failures.push({ id, setup: String(error) });
        } finally {
          await playwrightPage.close();
        }
      }
    });
    await writeFile(resultsPath('close-parity', `report-${theme}-${width}.json`), JSON.stringify({ rows, failures }, null, 2));
    assert.equal(rows.length, panels.length, `all panels captured (${JSON.stringify(failures)})`);
    assert.deepEqual(failures, []);
  });
}
