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

function select(anchor: Node, anchorOffset: number, focus: Node, focusOffset: number) {
  window.getSelection()!.setBaseAndExtent(anchor, anchorOffset, focus, focusOffset);
}

describe('shouldSuppressNativeContextMenu: data-native-copy-region', () => {
  const REGION = '<article id="r" data-native-copy-region><p id="p">alpha beta</p><p id="q">gamma</p></article><p id="out">outside text</p>';
  afterEach(() => { window.getSelection()?.removeAllRanges(); });

  it('allows native menu when right-clicking inside a region with a non-collapsed selection in it', () => {
    const host = mountHtml(REGION);
    const text = host.querySelector('#p')!.firstChild!;
    select(text, 0, text, 5);
    expect(decide(host.querySelector('#p')!)).toBe(false);
  });

  it('allows a selection spanning two blocks of the same region', () => {
    const host = mountHtml(REGION);
    select(host.querySelector('#p')!.firstChild!, 2, host.querySelector('#q')!.firstChild!, 3);
    expect(decide(host.querySelector('#q')!)).toBe(false);
  });

  it('allows when the event origin is the region element itself', () => {
    const host = mountHtml(REGION);
    const text = host.querySelector('#p')!.firstChild!;
    select(text, 0, text, 5);
    expect(decide(host.querySelector('#r')!)).toBe(false);
  });

  it('allows when selection anchors are text nodes and origin is a nested inline element', () => {
    const host = mountHtml('<article data-native-copy-region><p>a <strong id="s">bold</strong> c</p></article>');
    const bold = host.querySelector('#s')!.firstChild!;
    select(bold, 0, bold, 4);
    expect(decide(host.querySelector('#s')!)).toBe(false);
  });

  it('suppresses with no selection', () => {
    const host = mountHtml(REGION);
    window.getSelection()!.removeAllRanges();
    expect(decide(host.querySelector('#p')!)).toBe(true);
  });

  it('suppresses with a collapsed selection inside the region', () => {
    const host = mountHtml(REGION);
    const text = host.querySelector('#p')!.firstChild!;
    select(text, 2, text, 2);
    expect(decide(host.querySelector('#p')!)).toBe(true);
  });

  it('suppresses when the selection is elsewhere in the page', () => {
    const host = mountHtml(REGION);
    const out = host.querySelector('#out')!.firstChild!;
    select(out, 0, out, 7);
    expect(decide(host.querySelector('#p')!)).toBe(true);
  });

  it('suppresses when the selection spans from inside the region to outside', () => {
    const host = mountHtml(REGION);
    select(host.querySelector('#p')!.firstChild!, 0, host.querySelector('#out')!.firstChild!, 4);
    expect(decide(host.querySelector('#p')!)).toBe(true);
  });

  it('suppresses when the selection spans from outside into the region', () => {
    const host = mountHtml(REGION);
    select(host.querySelector('#out')!.firstChild!, 0, host.querySelector('#p')!.firstChild!, 4);
    expect(decide(host.querySelector('#p')!)).toBe(true);
  });

  it('suppresses when selection is inside one region but right-click is in a different region', () => {
    const host = mountHtml('<article id="a" data-native-copy-region>one two</article><article id="b" data-native-copy-region>three</article>');
    const a = host.querySelector('#a')!.firstChild!;
    select(a, 0, a, 3);
    expect(decide(host.querySelector('#b')!)).toBe(true);
  });

  it('suppresses a right-click outside any region even if a region holds a selection', () => {
    const host = mountHtml(REGION);
    const text = host.querySelector('#p')!.firstChild!;
    select(text, 0, text, 5);
    expect(decide(host.querySelector('#out')!)).toBe(true);
  });

  it('does not make non-region elements opt in via a similarly named attribute', () => {
    const host = mountHtml('<article id="r" data-native-copy="">text</article>');
    const text = host.querySelector('#r')!.firstChild!;
    select(text, 0, text, 4);
    expect(decide(host.querySelector('#r')!)).toBe(true);
  });

  it('keeps existing behavior: button inside a region with selection stays suppressed', () => {
    const host = mountHtml('<article data-native-copy-region><span id="t">some text</span><button id="b">go</button></article>');
    const text = host.querySelector('#t')!.firstChild!;
    select(text, 0, text, 4);
    expect(decide(host.querySelector('#b')!)).toBe(true);
  });

  it('keeps existing behavior: input/textarea/contenteditable inside a region still allowed without selection', () => {
    const host = mountHtml('<article data-native-copy-region><input id="i"><textarea id="a"></textarea><div id="e" contenteditable="true">x</div></article>');
    for (const id of ['i', 'a', 'e']) expect(decide(host.querySelector(`#${id}`)!)).toBe(false);
  });

  it('keeps existing behavior: contenteditable="false" nested in editable inside region stays suppressed without selection', () => {
    const host = mountHtml('<article data-native-copy-region><div contenteditable="true"><span id="t" contenteditable="false">chip</span></div></article>');
    expect(decide(host.querySelector('#t')!)).toBe(true);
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
