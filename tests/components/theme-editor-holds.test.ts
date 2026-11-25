// Selection-prompt holds are counted: overlapping confirmation dialogs (Exit, Updates) each defer
// the theme editor's discard prompt, and it opens only after the last one has released.
import { fireEvent, render, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import ThemeEditor from '../../src/components/ThemeEditor.svelte';
import { ExitController } from '../../src/features/settings/powerExitControllers.svelte';
import { UpdatesController } from '../../src/features/settings/updatesController.svelte';
import { requestShellThemeSelection } from '../../src/lib/themes';
import { createMockEvents } from '../support/mockIpc';
import { createSettingsFeed } from '../support/settingsFeed';
import { createUiStateIpc } from '../support/uiStateIpc';
import { tauriMocks } from './setup';

beforeEach(() => {
  localStorage.clear();
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
  const events = createMockEvents();
  const ui = createUiStateIpc(events);
  tauriMocks().listen.mockImplementation(events.listen);
  tauriMocks().invoke.mockImplementation(async (command: string, args?: unknown) => {
    if (command in ui.handlers) return (ui.handlers as Record<string, (value: unknown) => unknown>)[command](args);
    return undefined;
  });
});

async function openDraft() {
  const view = render(ThemeEditor);
  await fireEvent.click(view.getByRole('button', { name: 'Create copy' }));
  await view.findByRole('textbox', { name: 'Theme name' });
  return { view, editor: view.component };
}

const settled = () => new Promise((resolve) => setTimeout(resolve, 20));

describe('ThemeEditor selection-prompt holds', () => {
  it('prompts only after every hold is released', async () => {
    const { view, editor } = await openDraft();
    expect(editor.deferSelectionPrompt()).toBe(true);
    expect(editor.deferSelectionPrompt()).toBe(true);
    const request = requestShellThemeSelection('nord');
    await settled();
    expect(view.queryByRole('alertdialog')).toBeNull();

    editor.resumeSelectionPrompt();
    await settled();
    expect(view.queryByRole('alertdialog')).toBeNull();

    editor.resumeSelectionPrompt();
    expect(await view.findByRole('alertdialog')).toBeTruthy();
    expect(editor.deferSelectionPrompt()).toBe(false);
    await fireEvent.click(view.getByRole('button', { name: /keep editing/i }));
    expect(await request).toBe(false);
  });

  it('an unmatched release never cancels a later hold', async () => {
    const { view, editor } = await openDraft();
    editor.resumeSelectionPrompt();
    expect(editor.deferSelectionPrompt()).toBe(true);
    const request = requestShellThemeSelection('nord');
    await settled();
    expect(view.queryByRole('alertdialog')).toBeNull();
    editor.resumeSelectionPrompt();
    expect(await view.findByRole('alertdialog')).toBeTruthy();
    await fireEvent.click(view.getByRole('button', { name: /keep editing/i }));
    expect(await request).toBe(false);
  });
});

describe('dialogs that hold the prompt release it once per opening', () => {
  function countingTheme() {
    let holds = 0;
    return {
      holds: () => holds,
      deferSelectionPrompt: () => { holds += 1; return true; },
      resumeSelectionPrompt: () => { holds -= 1; }
    };
  }
  const click = () => new MouseEvent('click');

  it('Exit reopened before its cancel settles keeps one hold', async () => {
    const theme = countingTheme();
    const exit = new ExitController(() => theme);
    exit.open(click());
    exit.cancel();
    exit.open(click());
    await tick();
    expect(theme.holds()).toBe(1);
    exit.cancel();
    await waitFor(() => expect(theme.holds()).toBe(0));
  });

  it('a failed exit request releases its hold', async () => {
    const theme = countingTheme();
    const exit = new ExitController(() => theme, async () => { throw new Error('busy'); });
    exit.open(click());
    await exit.confirm();
    expect(theme.holds()).toBe(0);
  });

  it('Updates reopened before its cancel settles keeps one hold', async () => {
    const theme = countingTheme();
    tauriMocks().listen.mockResolvedValue(vi.fn());
    // The status is the Rust `updater` feed: the first frame of the controller's subscription.
    const feed = createSettingsFeed({ updater: { state: 'readyToInstall', version: '9.9.9', currentVersion: '0.1.0' } });
    tauriMocks().invoke.mockImplementation(feed.wrap(async () => undefined, 'settings-panel'));
    const updates = new UpdatesController(() => theme);
    const dispose = updates.mount();
    await waitFor(() => expect(updates.status?.state).toBe('readyToInstall'));
    updates.openInstall(click());
    expect(theme.holds()).toBe(1);
    updates.cancelInstall();
    updates.openInstall(click());
    await tick();
    expect(theme.holds()).toBe(1);
    updates.cancelInstall();
    await waitFor(() => expect(theme.holds()).toBe(0));
    dispose();
  });
});
