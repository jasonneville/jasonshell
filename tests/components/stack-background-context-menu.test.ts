import { afterEach, describe, expect, it } from 'vitest';
import { ContextMenuController } from '../../src/features/stack-browser/contextMenuController.svelte';

// Real handler, minimal core stub: the popup background handler must leave a [data-native-copy-region]
// (the markdown preview) to the window-level policy, while still owning every other background click.
function makeController() {
  const core = { gitStatusPopupOpen: false, rowMenu: null, backgroundMenu: null as { x: number; y: number } | null } as never;
  const controller = new ContextMenuController(core, {} as never);
  return { controller, core: core as unknown as { backgroundMenu: { x: number; y: number } | null } };
}

function fire(target: Element) {
  let stopped = false;
  const event = new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 10, clientY: 20 });
  event.stopPropagation = () => { stopped = true; };
  Object.defineProperty(event, 'target', { value: target });
  return { event, wasStopped: () => stopped };
}

afterEach(() => { document.body.innerHTML = ''; });

describe('ContextMenuController.handleBackgroundContextMenu and native copy regions', () => {
  function mount() {
    document.body.innerHTML = '<section class="stack-popup"><article data-native-copy-region><p id="in">text <strong id="deep">bold</strong></p></article><div id="bg">empty</div></section>';
    return (id: string) => document.querySelector(`#${id}`)!;
  }

  it.each(['in', 'deep'])('ignores a right-click on #%s inside the copy region (no preventDefault, no stop, no menu)', (id) => {
    const q = mount();
    const { controller, core } = makeController();
    const { event, wasStopped } = fire(q(id));
    controller.handleBackgroundContextMenu(event);
    expect(event.defaultPrevented).toBe(false);
    expect(wasStopped()).toBe(false);
    expect(core.backgroundMenu).toBeNull();
  });

  it('control: a right-click on plain stack background still opens the background menu', () => {
    const q = mount();
    const { controller, core } = makeController();
    const { event, wasStopped } = fire(q('bg'));
    controller.handleBackgroundContextMenu(event);
    expect(event.defaultPrevented).toBe(true);
    expect(wasStopped()).toBe(true);
    expect(core.backgroundMenu).toEqual({ x: 10, y: 20 });
  });
});
