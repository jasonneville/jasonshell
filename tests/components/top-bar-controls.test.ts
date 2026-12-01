import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import { installTopBarEnv, pointerEvent, stubSiblingRects, type TopBarEnv } from '../support/topBarHarness';

// Non-search TopBar behaviour: hotkey/native events, panel toggles and dismissal, Stack Browser toggle, settings
// press semantics, snip, mic hotkey, resize handle, clock, control reorder.
vi.mock('@tauri-apps/api/event', async () => (await import('../support/topBarHarness')).eventMockFactory());
vi.mock('@tauri-apps/api/window', async () => (await import('../support/topBarHarness')).windowMockFactory());
vi.mock('@tauri-apps/api/webviewWindow', async () => (await import('../support/topBarHarness')).webviewMockFactory());

let env: TopBarEnv;

beforeEach(() => { env = installTopBarEnv(); });

async function mount(options: Parameters<typeof installTopBarEnv>[0] = undefined) {
  if (options) env = installTopBarEnv(options);
  render(TopBar);
  await screen.findByRole('button', { name: 'Open search' });
  await waitFor(() => expect(env.events.listenerCount('stack-popup:closed')).toBe(1));
  await waitFor(() => expect(env.feed.subscribers('stack-pins').map((sub) => sub.label)).toEqual(['top-bar']));
  // Settings are the `settings` feed's first frame: loaded once the bar acknowledged it.
  // A bounded wait on real timers: a few tests below fake `setInterval`, which `waitFor` polls with.
  for (let attempt = 0; attempt < 200 && !env.feed.ackCalls.some((ack) => ack.topic === 'settings'); attempt += 1) await new Promise((resolve) => setTimeout(resolve, 5));
  expect(env.feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true);
  await waitFor(() => expect(env.commands()).toContain('resize_shell_bar'));
  await new Promise((resolve) => setTimeout(resolve, 30));
  env.ipc.reset();
}
const button = (name: string | RegExp) => screen.getByRole('button', { name });
const expanded = (name: string | RegExp) => button(name).getAttribute('aria-expanded');
const settle = (ms = 20) => new Promise((resolve) => setTimeout(resolve, ms));
const count = (command: string) => env.ipc.callsOf(command as never).length;

describe('native and hotkey events', () => {
  it('the terminal hotkey opens the terminal panel and a second press closes it', async () => {
    await mount();
    await env.events.emit('terminal:toggle-panel');
    await waitFor(() => expect(env.commands()).toContain('show_terminal_panel'));
    await waitFor(() => expect(expanded('Open persistent terminal')).toBe('true'));
    await env.events.emit('terminal:toggle-panel');
    await waitFor(() => expect(env.commands()).toContain('hide_terminal_panel'));
    expect(expanded('Open persistent terminal')).toBe('false');
  });

  it('the quick commands hotkey toggles the quick commands panel', async () => {
    await mount();
    await env.events.emit('quick-commands:toggle');
    await waitFor(() => expect(count('show_command_panel')).toBe(1));
    await waitFor(() => expect(expanded('Open quick commands')).toBe('true'));
    await env.events.emit('quick-commands:toggle');
    await waitFor(() => expect(expanded('Open quick commands')).toBe('false'));
    expect(env.commands()).toContain('hide_command_panel');
  });

  it('a quick command notification opens the panel targeted at that notification', async () => {
    await mount();
    await env.events.emit('quick-command-notification:open-panel', { id: 'note-7' });
    await waitFor(() => expect(count('show_command_panel')).toBe(1));
    expect((env.ipc.argsOf('show_command_panel')[0].request as Record<string, unknown>).notificationId).toBe('note-7');
    await env.events.emit('quick-command-notification:open-panel', { id: '' });
    await env.events.emit('quick-command-notification:open-panel', {});
    await settle();
    expect(count('show_command_panel')).toBe(1);
  });

  it('the settings open request shows Settings anchored to the settings button as a toggle', async () => {
    await mount();
    await env.events.emit('settings:open-requested');
    await waitFor(() => expect(count('show_settings_panel')).toBe(1));
    expect(env.ipc.argsOf('show_settings_panel')[0].request).toMatchObject({ toggle: true });
  });

  it('the Stack Browser hotkey toggles the popup', async () => {
    await mount();
    await env.events.emit('stack-browser:toggle');
    await waitFor(() => expect(count('toggle_stack_popup')).toBe(1));
    await waitFor(() => expect(expanded('Toggle Stack Browser')).toBe('true'));
  });

  it('the speech hotkey starts capture with the reservation made by the native side', async () => {
    env = installTopBarEnv();
    env.ipc.on('start_speech_capture', () => ({ nonce: 5, status: 'recording' }) as never);
    await mount();
    await env.events.emit('speech:toggle', { kind: 'start', reservationId: 9 });
    await waitFor(() => expect(env.ipc.argsOf('start_speech_capture')).toEqual([{ request: { reservationId: 9 } }]));
    expect(await screen.findByRole('button', { name: 'Stop recording and transcribe' })).toBeTruthy();
    expect(count('capture_speech_paste_target')).toBe(0);
  });

  it('the speech hotkey stop for the active nonce stops that capture; a stale nonce does not', async () => {
    env.ipc.on('start_speech_capture', () => ({ nonce: 5, status: 'recording' }) as never);
    env.ipc.on('stop_speech_capture', () => ({ nonce: 5, status: 'transcribing' }) as never);
    await mount();
    await env.events.emit('speech:toggle', { kind: 'start', reservationId: 9 });
    await screen.findByRole('button', { name: 'Stop recording and transcribe' });
    await env.events.emit('speech:toggle', { kind: 'stop', nonce: 4 });
    await settle();
    expect(count('stop_speech_capture')).toBe(0);
    await env.events.emit('speech:toggle', { kind: 'stop', nonce: 5 });
    await waitFor(() => expect(env.ipc.argsOf('stop_speech_capture')).toEqual([{ request: { nonce: 5 } }]));
  });
});

describe('panel toggling and dismissal', () => {
  const panels: Array<[string, string, string, string]> = [
    ['Open persistent terminal', 'show_terminal_panel', 'hide_terminal_panel', 'terminal-panel:closed'],
    ['Open quick commands', 'show_command_panel', 'hide_command_panel', 'command-panel:closed'],
    ['Open notification area icons', 'show_tray_panel', 'hide_tray_panel', 'tray-panel:closed'],
    ['Open sound controls', 'show_audio_panel', 'hide_audio_panel', 'audio-panel:closed'],
    ['Open calendar', 'show_calendar_panel', 'hide_calendar_panel', 'calendar-panel:closed']
  ];
  const find = (label: string) => label === 'Open calendar' ? /^Open calendar/ : label;

  for (const [label, show, hide, closedEvent] of panels) {
    it(`${label}: a second click hides it again and collapses the control`, async () => {
      await mount();
      await fireEvent.click(button(find(label)));
      await waitFor(() => expect(expanded(find(label))).toBe('true'));
      await fireEvent.click(button(find(label)));
      await waitFor(() => expect(env.commands()).toContain(hide));
      await waitFor(() => expect(expanded(find(label))).toBe('false'));
      expect(count(show)).toBe(1);
    });

    it(`${label}: the native closed event collapses the control without another hide`, async () => {
      await mount();
      await fireEvent.click(button(find(label)));
      await waitFor(() => expect(expanded(find(label))).toBe('true'));
      const hides = count(hide);
      await env.events.emit(closedEvent);
      await waitFor(() => expect(expanded(find(label))).toBe('false'));
      expect(count(hide)).toBe(hides);
    });

    it(`${label}: a failed show leaves the control collapsed`, async () => {
      const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
      await mount();
      env.ipc.on(show as never, () => { throw new Error('no window'); });
      await fireEvent.click(button(find(label)));
      await waitFor(() => expect(count(show)).toBe(1));
      await waitFor(() => expect(expanded(find(label))).toBe('false'));
      errors.mockRestore();
    });
  }

  it('opening the terminal then pressing elsewhere on the bar dismisses it; pressing its own button does not', async () => {
    await mount();
    await fireEvent.click(button('Open persistent terminal'));
    await waitFor(() => expect(expanded('Open persistent terminal')).toBe('true'));
    env.ipc.reset();
    await fireEvent.pointerDown(button('Open persistent terminal'));
    await settle();
    expect(count('hide_terminal_panel')).toBe(0);
    await fireEvent.pointerDown(document.body);
    await waitFor(() => expect(count('hide_terminal_panel')).toBe(1));
    expect(expanded('Open persistent terminal')).toBe('false');
  });

  it('quick commands and sound panels also dismiss on an outside press but not on their own control', async () => {
    await mount();
    await fireEvent.click(button('Open quick commands'));
    await waitFor(() => expect(expanded('Open quick commands')).toBe('true'));
    await fireEvent.pointerDown(button('Open quick commands'));
    await settle();
    expect(count('hide_command_panel')).toBe(0);
    await fireEvent.pointerDown(document.body);
    await waitFor(() => expect(count('hide_command_panel')).toBe(1));
    await fireEvent.click(button('Open sound controls'));
    await waitFor(() => expect(expanded('Open sound controls')).toBe('true'));
    await fireEvent.pointerDown(document.body);
    await waitFor(() => expect(count('hide_audio_panel')).toBeGreaterThan(0));
    await waitFor(() => expect(expanded('Open sound controls')).toBe('false'));
  });

  it('the tray panel dismisses on an outside press', async () => {
    await mount();
    await fireEvent.click(button('Open notification area icons'));
    await waitFor(() => expect(expanded('Open notification area icons')).toBe('true'));
    await fireEvent.pointerDown(document.body);
    await waitFor(() => expect(count('hide_tray_panel')).toBeGreaterThan(0));
    await waitFor(() => expect(expanded('Open notification area icons')).toBe('false'));
  });

  it('sound and quick commands never end up open together', async () => {
    await mount();
    await fireEvent.click(button('Open sound controls'));
    await waitFor(() => expect(expanded('Open sound controls')).toBe('true'));
    await fireEvent.click(button('Open quick commands'));
    await waitFor(() => expect(expanded('Open quick commands')).toBe('true'));
    expect(expanded('Open sound controls')).toBe('false');
    expect(env.commands()).toContain('hide_audio_panel');
  });

  it('opening the calendar collapses a previously open panel', async () => {
    await mount();
    await fireEvent.click(button('Open notification area icons'));
    await waitFor(() => expect(expanded('Open notification area icons')).toBe('true'));
    await fireEvent.click(button(/^Open calendar/));
    await waitFor(() => expect(expanded(/^Open calendar/)).toBe('true'));
    expect(expanded('Open notification area icons')).toBe('false');
    expect(env.commands()).toContain('hide_tray_panel');
  });
});

describe('Stack Browser button', () => {
  it('opens when the shell reports the popup open, and hides the other panels', async () => {
    await mount();
    await fireEvent.click(button('Toggle Stack Browser'));
    await waitFor(() => expect(expanded('Toggle Stack Browser')).toBe('true'));
    for (const hide of ['hide_audio_panel', 'hide_tray_panel', 'hide_command_panel', 'hide_terminal_panel', 'hide_calendar_panel', 'hide_search_panel']) {
      await waitFor(() => expect(env.commands(), hide).toContain(hide));
    }
  });

  it('while open, a click only requests a close; the control collapses when the popup says it closed', async () => {
    await mount();
    const bar = document.querySelector('.top-bar');
    expect(bar).not.toBeNull();
    expect(bar!.classList.contains('stack-browser-docked')).toBe(false);
    await fireEvent.click(button('Toggle Stack Browser'));
    await waitFor(() => expect(expanded('Toggle Stack Browser')).toBe('true'));
    await waitFor(() => expect(bar!.classList.contains('stack-browser-docked')).toBe(true));
    env.ipc.reset();
    await fireEvent.click(button('Toggle Stack Browser'));
    await waitFor(() => expect(count('toggle_stack_popup')).toBe(1));
    expect(expanded('Toggle Stack Browser')).toBe('true');
    expect(bar!.classList.contains('stack-browser-docked')).toBe(true);
    await env.events.emit('stack-popup:closed');
    await waitFor(() => expect(expanded('Toggle Stack Browser')).toBe('false'));
    await waitFor(() => expect(bar!.classList.contains('stack-browser-docked')).toBe(false));
  });

  it('when the shell has no popup to toggle, the first pinned folder is opened instead', async () => {
    env = installTopBarEnv({ pins: [{ id: 'a', name: 'Alpha', path: 'C:\\work\\alpha' }] });
    env.ipc.on('toggle_stack_popup', () => null as never);
    await mount();
    await screen.findByRole('button', { name: 'Open pinned folder Alpha' });
    await fireEvent.click(button('Toggle Stack Browser'));
    await waitFor(() => expect(env.ipc.argsOf('show_stack_popup').map((args) => (args.request as { path: string }).path)).toEqual(['C:\\work\\alpha']));
  });

  it('a failed toggle leaves the control collapsed', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    env.ipc.on('toggle_stack_popup', () => { throw new Error('nope'); });
    await mount();
    await fireEvent.click(button('Toggle Stack Browser'));
    await waitFor(() => expect(count('toggle_stack_popup')).toBe(1));
    expect(expanded('Toggle Stack Browser')).toBe('false');
    expect(document.querySelector('.top-bar')!.classList.contains('stack-browser-docked')).toBe(false);
    errors.mockRestore();
  });

  it('pressing elsewhere on the bar while the popup is open asks it to close; pressing the Stack button does not', async () => {
    await mount();
    await fireEvent.click(button('Toggle Stack Browser'));
    await waitFor(() => expect(expanded('Toggle Stack Browser')).toBe('true'));
    env.ipc.reset();
    await fireEvent.pointerDown(button('Toggle Stack Browser'));
    await settle();
    expect(count('toggle_stack_popup')).toBe(0);
    await fireEvent.pointerDown(document.body);
    await waitFor(() => expect(env.ipc.argsOf('toggle_stack_popup')).toEqual([{ closeOnly: true }]));
  });
});

describe('settings button press semantics', () => {
  it('a primary pointer press opens Settings immediately as a toggle anchored to the button', async () => {
    await mount();
    const settings = button('Open JasonShell settings');
    await fireEvent(settings, pointerEvent('pointerdown', { button: 0, isPrimary: true }));
    await waitFor(() => expect(count('show_settings_panel')).toBe(1));
    const request = env.ipc.argsOf('show_settings_panel')[0].request as { anchorLeft: number; anchorWidth: number; toggle: boolean };
    expect(request.toggle).toBe(true);
    expect(typeof request.anchorLeft).toBe('number');
    expect(typeof request.anchorWidth).toBe('number');
    expect(env.commands()).toContain('hide_search_panel');
  });

  it('the click that follows a pointer press does not open it a second time', async () => {
    await mount();
    const settings = button('Open JasonShell settings');
    await fireEvent(settings, pointerEvent('pointerdown', { button: 0, isPrimary: true }));
    await waitFor(() => expect(count('show_settings_panel')).toBe(1));
    await fireEvent.click(settings, { detail: 1 });
    await settle();
    expect(count('show_settings_panel')).toBe(1);
  });

  it('keyboard activation (click without a pointer press) still opens Settings', async () => {
    await mount();
    await fireEvent.click(button('Open JasonShell settings'), { detail: 0 });
    await waitFor(() => expect(count('show_settings_panel')).toBe(1));
  });

  it('secondary-button and non-primary pointer presses do nothing', async () => {
    await mount();
    const settings = button('Open JasonShell settings');
    await fireEvent(settings, pointerEvent('pointerdown', { button: 2, isPrimary: true }));
    await fireEvent(settings, pointerEvent('pointerdown', { button: 0, isPrimary: false }));
    await settle();
    expect(count('show_settings_panel')).toBe(0);
  });

  it('a failing Settings show does not break the bar', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    env.ipc.on('show_settings_panel', () => { throw new Error('boom'); });
    await mount();
    await fireEvent(button('Open JasonShell settings'), pointerEvent('pointerdown', { button: 0, isPrimary: true }));
    await waitFor(() => expect(count('show_settings_panel')).toBe(1));
    await settle();
    await fireEvent.click(button('Open search'));
    await waitFor(() => expect(expanded('Open search')).toBe('true'));
    errors.mockRestore();
  });
});

describe('snip button', () => {
  it('starts one snip per click and is disabled while the request is pending', async () => {
    let finish!: () => void;
    env.ipc.on('start_snip', () => new Promise((resolve) => { finish = () => resolve({ generation: '1', captureId: 'cap' } as never); }) as never);
    await mount();
    await fireEvent.click(button('Capture screen region'));
    await waitFor(() => expect(count('start_snip')).toBe(1));
    await waitFor(() => expect((button('Capture screen region') as HTMLButtonElement).disabled).toBe(true));
    await fireEvent.click(button('Capture screen region'));
    expect(count('start_snip')).toBe(1);
    finish();
    await waitFor(() => expect((button('Capture screen region') as HTMLButtonElement).disabled).toBe(false));
  });

  it('a generic failure shows an alert; a timeout failure shows the timeout alert; a retry clears it', async () => {
    env.ipc.on('start_snip', () => { throw new Error('capture-failed'); });
    await mount();
    await fireEvent.click(button('Capture screen region'));
    expect((await screen.findByRole('alert')).textContent).toBe('Could not capture screen. Try again.');
    env.ipc.on('start_snip', () => { throw { code: 'timeout', message: 'readiness timeout' }; });
    await fireEvent.click(button('Capture screen region'));
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('Screen snip timed out. Try again.'));
    env.ipc.on('start_snip', () => ({ generation: '2', captureId: 'ok' }) as never);
    await fireEvent.click(button('Capture screen region'));
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
  });

  it('native hotkey failure feedback shows an alert; only newer attempts can change it', async () => {
    await mount();
    await env.events.emit('snip:hotkey_feedback', { attempt: '3', status: 'error', code: 'readiness-timeout' });
    expect((await screen.findByRole('alert')).textContent).toBe('Screen snip timed out. Try again.');
    await env.events.emit('snip:hotkey_feedback', { attempt: '2', status: 'error', code: 'capture-failed' });
    expect(screen.getByRole('alert').textContent).toBe('Screen snip timed out. Try again.');
    await env.events.emit('snip:hotkey_feedback', { attempt: '4', status: 'started', code: null });
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
  });

  it('malformed hotkey feedback is ignored', async () => {
    await mount();
    await env.events.emit('snip:hotkey_feedback', { attempt: '0', status: 'error', code: 'capture-failed' });
    await env.events.emit('snip:hotkey_feedback', { attempt: '5', status: 'error', code: 'made-up' });
    await env.events.emit('snip:hotkey_feedback', 'nonsense');
    await settle();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('pressing the snip button leaves open panels alone while any other press dismisses them', async () => {
    await mount();
    await fireEvent.click(button('Open persistent terminal'));
    await waitFor(() => expect(expanded('Open persistent terminal')).toBe('true'));
    env.ipc.reset();
    await fireEvent.pointerDown(button('Capture screen region'));
    await settle();
    expect(count('hide_terminal_panel')).toBe(0);
    await fireEvent.pointerDown(document.body);
    await waitFor(() => expect(count('hide_terminal_panel')).toBe(1));
  });
});

describe('bar height resize handle', () => {
  const unlocked = { settings: { ui: { lockTopBarHeight: false, topBarHeightLogical: 23.4 } } };
  const handle = () => screen.getByRole('button', { name: 'Resize top bar' });
  const frame = () => new Promise((resolve) => requestAnimationFrame(() => setTimeout(resolve, 0)));
  const resizes = () => env.ipc.argsOf('resize_shell_bar').map((args) => args.request as { edge: string; heightLogical: number });
  beforeEach(() => {
    env.ipc.on('save_shell_bar_height', ({ request }) => ({ ...env.settings, ui: { ...env.settings.ui, topBarHeightLogical: (request as { heightLogical: number }).heightLogical } }) as never);
  });

  it('is absent while the height is locked', async () => {
    await mount();
    expect(screen.queryByRole('button', { name: 'Resize top bar' })).toBeNull();
  });

  it('applies the persisted height to the native bar on load', async () => {
    env = installTopBarEnv(unlocked);
    render(TopBar);
    await waitFor(() => expect(resizes()[0]).toEqual({ edge: 'top', heightLogical: 23.4 }));
  });

  it('dragging resizes the native bar while moving and saves the final height once on release', async () => {
    await mount(unlocked);
    env.ipc.on('save_shell_bar_height', ({ request }) => ({ ...env.settings, ui: { ...env.settings.ui, topBarHeightLogical: (request as { heightLogical: number }).heightLogical } }) as never);
    await fireEvent(handle(), pointerEvent('pointerdown', { y: 5, button: 0 }));
    await fireEvent(handle(), pointerEvent('pointermove', { y: 15 }));
    await frame();
    await waitFor(() => expect(resizes().map((r) => r.heightLogical)).toContain(33.4));
    expect(count('save_shell_bar_height')).toBe(0);
    await fireEvent(handle(), pointerEvent('pointermove', { y: 25 }));
    await fireEvent(handle(), pointerEvent('pointerup', { y: 25 }));
    await waitFor(() => expect(env.ipc.argsOf('save_shell_bar_height')).toEqual([{ request: { edge: 'top', heightLogical: 43.4 } }]));
    await waitFor(() => expect(resizes().at(-1)).toEqual({ edge: 'top', heightLogical: 43.4 }));
  });

  it('clamps the height between the minimum and maximum', async () => {
    await mount(unlocked);
    await fireEvent(handle(), pointerEvent('pointerdown', { y: 200, button: 0 }));
    await fireEvent(handle(), pointerEvent('pointermove', { y: 900 }));
    await fireEvent(handle(), pointerEvent('pointerup', { y: 900 }));
    await waitFor(() => expect(env.ipc.argsOf('save_shell_bar_height').at(-1)).toEqual({ request: { edge: 'top', heightLogical: 120 } }));
    await fireEvent(handle(), pointerEvent('pointerdown', { y: 200, button: 0 }));
    await fireEvent(handle(), pointerEvent('pointermove', { y: -900 }));
    await fireEvent(handle(), pointerEvent('pointerup', { y: -900 }));
    await waitFor(() => expect(env.ipc.argsOf('save_shell_bar_height').at(-1)).toEqual({ request: { edge: 'top', heightLogical: 18 } }));
  });

  it('only the primary button starts a resize and moves without a press do nothing', async () => {
    await mount(unlocked);
    await fireEvent(handle(), pointerEvent('pointermove', { y: 50 }));
    await fireEvent(handle(), pointerEvent('pointerdown', { y: 5, button: 2 }));
    await fireEvent(handle(), pointerEvent('pointermove', { y: 50 }));
    await fireEvent(handle(), pointerEvent('pointerup', { y: 50 }));
    await frame();
    expect(count('resize_shell_bar')).toBe(0);
    expect(count('save_shell_bar_height')).toBe(0);
  });

  it('a failed save is reported to the console and does not break later drags', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    await mount(unlocked);
    env.ipc.on('save_shell_bar_height', () => { throw new Error('disk full'); });
    await fireEvent(handle(), pointerEvent('pointerdown', { y: 5, button: 0 }));
    await fireEvent(handle(), pointerEvent('pointermove', { y: 15 }));
    await fireEvent(handle(), pointerEvent('pointerup', { y: 15 }));
    await waitFor(() => expect(count('save_shell_bar_height')).toBe(1));
    await settle();
    await fireEvent(handle(), pointerEvent('pointerdown', { y: 5, button: 0 }));
    await fireEvent(handle(), pointerEvent('pointermove', { y: 9 }));
    await fireEvent(handle(), pointerEvent('pointerup', { y: 9 }));
    await waitFor(() => expect(count('save_shell_bar_height')).toBe(2));
    errors.mockRestore();
  });
});

describe('clock and calendar', () => {
  afterEach(() => vi.useRealTimers());
  const label = () => button(/^Open calendar/).getAttribute('aria-label') ?? '';

  it('the calendar button names the current time and date and keeps ticking', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
    vi.setSystemTime(new Date(2026, 10, 23, 9, 5, 0));
    await mount();
    const first = label();
    expect(first).toMatch(/^Open calendar\. Current time .+ on .+/);
    expect(first).toContain('9:05');
    vi.setSystemTime(new Date(2026, 10, 23, 10, 6, 0));
    await vi.advanceTimersByTimeAsync(1_100);
    await waitFor(() => expect(label()).toContain('10:06'));
  });

  it('a changed time preference (24 hour, seconds) updates the label live', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
    vi.setSystemTime(new Date(2026, 10, 23, 15, 7, 9));
    await mount();
    expect(label()).toContain('3:07');
    // Another window saves preferences; Rust announces the committed UI state on the `ui-state` feed.
    env.uiState.handlers.save_ui_state({ request: { section: 'preferences', expectedRevision: env.uiState.revision('preferences'), value: { use24HourTime: true, showSeconds: true } } });
    await waitFor(() => expect(label()).toContain('15:07:09'));
  });

  it('clicking the clock opens the calendar anchored to it', async () => {
    await mount();
    await fireEvent.click(button(/^Open calendar/));
    await waitFor(() => expect(count('show_calendar_panel')).toBe(1));
    expect(button(/^Open calendar/).getAttribute('aria-haspopup')).toBe('dialog');
  });
});

describe('control reordering', () => {
  let restoreRects: () => void;
  beforeEach(() => { restoreRects = stubSiblingRects(); });
  afterEach(() => restoreRects());

  /** The order Rust holds (the renderer only caches it). */
  const stored = () => env.uiState.value<string[]>('controlOrder');
  const down = (target: Element, x: number, extra: { button?: number } = {}) => fireEvent(target, pointerEvent('pointerdown', { x, ...extra }));
  const moveTo = (target: Element, x: number) => fireEvent(target, pointerEvent('pointermove', { x }));
  const up = (target: Element, x: number) => fireEvent(target, pointerEvent('pointerup', { x }));
  const DEFAULT = ['terminal', 'command', 'tray', 'mic', 'sound', 'snip'];

  it('never writes the untouched default order into an absent Rust section', async () => {
    await mount();
    expect(stored()).toBeNull();
  });

  it('restores a saved order and heals unknown, duplicate and missing entries', async () => {
    env = installTopBarEnv();
    env.uiState.seed('controlOrder', ['snip', 'bogus', 'snip', 'terminal']);
    await mount();
    expect(stored()).toEqual(['snip', 'terminal', 'command', 'tray', 'mic', 'sound']);
  });

  it('an order with nothing usable falls back to the default order', async () => {
    env = installTopBarEnv();
    env.uiState.seed('controlOrder', ['bogus']);
    await mount();
    expect(stored()).toEqual(DEFAULT);
  });

  it('dragging a control past its neighbours persists the new order and suppresses the release click', async () => {
    await mount();
    const terminal = button('Open persistent terminal');
    await down(terminal, 10);
    await moveTo(terminal, 14);
    await moveTo(terminal, 95);
    await up(terminal, 95);
    expect(stored()).toEqual(['command', 'tray', 'terminal', 'mic', 'sound', 'snip']);
    await fireEvent.click(terminal, { detail: 1 });
    await settle();
    expect(count('show_terminal_panel')).toBe(0);
    await fireEvent.click(terminal, { detail: 1 });
    await waitFor(() => expect(count('show_terminal_panel')).toBe(1));
  });

  it('dragging left moves a control earlier', async () => {
    await mount();
    const sound = button('Open sound controls');
    await down(sound, 200);
    await moveTo(sound, 100);
    await up(sound, 100);
    expect(stored()?.indexOf('sound')).toBeLessThan(DEFAULT.indexOf('sound'));
  });

  it('movement below the threshold is a normal click and keeps the order', async () => {
    await mount();
    const terminal = button('Open persistent terminal');
    await down(terminal, 10);
    await moveTo(terminal, 12);
    await up(terminal, 12);
    expect(stored()).toBeNull();
    await fireEvent.click(terminal, { detail: 1 });
    await waitFor(() => expect(count('show_terminal_panel')).toBe(1));
  });

  it('a secondary-button press never starts a drag', async () => {
    await mount();
    const terminal = button('Open persistent terminal');
    await down(terminal, 10, { button: 2 });
    await moveTo(terminal, 95);
    await up(terminal, 95);
    expect(stored()).toBeNull();
  });

  it('a pointer cancel abandons the drag without reordering', async () => {
    await mount();
    const terminal = button('Open persistent terminal');
    await down(terminal, 10);
    await moveTo(terminal, 95);
    await fireEvent(terminal, pointerEvent('pointercancel', { x: 95 }));
    await up(terminal, 95);
    expect(stored()).toBeNull();
  });

  it('the snip button reorders like any other control and does not start a snip when dragged', async () => {
    await mount();
    const snip = button('Capture screen region');
    await down(snip, 300);
    await moveTo(snip, 200);
    await up(snip, 200);
    expect(stored()?.indexOf('snip')).toBeLessThan(DEFAULT.indexOf('snip'));
    await fireEvent.click(snip, { detail: 1 });
    await settle();
    expect(count('start_snip')).toBe(0);
  });
});

describe('tray hover preview events', () => {
  const trayControl = () => button('Open notification area icons').closest('.tray-control') as HTMLElement;

  it('a tray-panel:hover pin event from the panel keeps a hover-opened panel', async () => {
    await mount();
    await waitFor(() => expect(env.events.listenerCount('tray-panel:hover')).toBe(1));
    trayControl().dispatchEvent(new MouseEvent('pointerenter'));
    await waitFor(() => expect(env.commands()).toContain('show_tray_panel'), { timeout: 1000 });
    trayControl().dispatchEvent(new MouseEvent('pointerleave'));
    await env.events.emit('tray-panel:hover', { state: 'pin' });
    await settle(400);
    expect(env.commands()).not.toContain('hide_tray_panel');
  });

  it('a tray-panel:hover leave event hides a hover-opened panel', async () => {
    await mount();
    await waitFor(() => expect(env.events.listenerCount('tray-panel:hover')).toBe(1));
    trayControl().dispatchEvent(new MouseEvent('pointerenter'));
    await waitFor(() => expect(env.commands()).toContain('show_tray_panel'), { timeout: 1000 });
    await env.events.emit('tray-panel:hover', { state: 'enter' });
    await env.events.emit('tray-panel:hover', { state: 'leave' });
    await waitFor(() => expect(env.commands()).toContain('hide_tray_panel'), { timeout: 1000 });
  });
});
