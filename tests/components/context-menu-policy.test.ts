import { readFileSync } from 'node:fs';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
// Contract (FE-53): src/lib/contextMenuPolicy.ts exports `shouldSuppressNativeContextMenu(event: Event): boolean`.
// true = App's window handler must preventDefault (no native menu); false = leave the native edit menu alone.
import { shouldSuppressNativeContextMenu } from '../../src/lib/contextMenuPolicy';

function mountHtml(html: string): HTMLElement {
  const host = document.createElement('div');
  host.innerHTML = html;
  document.body.append(host);
  return host;
}

// Dispatches a real contextmenu event at `target` and returns what the policy decided at window level.
function decide(target: EventTarget): boolean {
  let suppress: boolean | null = null;
  const listener = (event: Event) => { suppress = shouldSuppressNativeContextMenu(event); };
  window.addEventListener('contextmenu', listener);
  target.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, composed: true }));
  window.removeEventListener('contextmenu', listener);
  if (suppress === null) throw new Error('contextmenu never reached window');
  return suppress;
}

afterEach(() => { document.body.innerHTML = ''; });

describe('shouldSuppressNativeContextMenu', () => {
  it.each(['text', 'search', 'email', 'url', 'tel', 'password', 'number'])('allows native menu in <input type=%s>', (type) => {
    const host = mountHtml(`<input type="${type}" id="t">`);
    expect(decide(host.querySelector('#t')!)).toBe(false);
  });

  it('allows native menu in an input with no type attribute', () => {
    const host = mountHtml('<input id="t">');
    expect(decide(host.querySelector('#t')!)).toBe(false);
  });

  it('allows native menu in textarea', () => {
    const host = mountHtml('<textarea id="t"></textarea>');
    expect(decide(host.querySelector('#t')!)).toBe(false);
  });

  it('allows native menu in readonly text controls (copy must stay available)', () => {
    const host = mountHtml('<input id="a" readonly value="x"><textarea id="b" readonly>x</textarea>');
    expect(decide(host.querySelector('#a')!)).toBe(false);
    expect(decide(host.querySelector('#b')!)).toBe(false);
  });

  it.each(['true', 'plaintext-only', ''])('allows native menu in contenteditable="%s" and descendants', (value) => {
    const host = mountHtml(`<div id="t" contenteditable="${value}"><span id="child">hello</span></div>`);
    expect(decide(host.querySelector('#t')!)).toBe(false);
    expect(decide(host.querySelector('#child')!)).toBe(false);
  });

  it('suppresses contenteditable="false" nested in an editable region', () => {
    const host = mountHtml('<div contenteditable="true"><span id="t" contenteditable="false">chip</span></div>');
    expect(decide(host.querySelector('#t')!)).toBe(true);
  });

  it.each(['checkbox', 'radio', 'range', 'button', 'submit', 'color', 'file'])('suppresses native menu on <input type=%s>', (type) => {
    const host = mountHtml(`<input type="${type}" id="t">`);
    expect(decide(host.querySelector('#t')!)).toBe(true);
  });

  it('suppresses on buttons, rows, bars and plain text', () => {
    const host = mountHtml('<button id="b">go</button><div role="row" id="r"><span id="c">cell</span></div><main id="m">text</main>');
    for (const id of ['b', 'r', 'c', 'm']) expect(decide(host.querySelector(`#${id}`)!)).toBe(true);
  });

  it('suppresses a button next to an input inside one label', () => {
    const host = mountHtml('<label><input id="i"><button id="b">clear</button></label>');
    expect(decide(host.querySelector('#b')!)).toBe(true);
    expect(decide(host.querySelector('#i')!)).toBe(false);
  });

  it('resolves the editable control inside an open shadow root via composedPath', () => {
    const host = mountHtml('<div id="h"></div>');
    const root = host.querySelector('#h')!.attachShadow({ mode: 'open' });
    root.innerHTML = '<input id="si">';
    expect(decide(root.querySelector('#si')!)).toBe(false);
  });

  it('does not throw for a non-element target (document)', () => {
    expect(decide(document)).toBe(true);
  });
});

describe('App.svelte wiring', () => {
  const source = readFileSync(path.resolve(process.cwd(), 'src/App.svelte'), 'utf8');

  it('imports the policy helper and no longer preventDefaults unconditionally', () => {
    expect(source).toMatch(/shouldSuppressNativeContextMenu/);
    expect(source).toMatch(/lib\/contextMenuPolicy/);
    expect(source).not.toMatch(/function suppressNativeContextMenu\(event: MouseEvent\) \{\s*event\.preventDefault\(\);\s*\}/);
  });

  it('still registers the window contextmenu handler', () => {
    expect(source).toMatch(/<svelte:window[^>]*oncontextmenu=/);
  });
});
