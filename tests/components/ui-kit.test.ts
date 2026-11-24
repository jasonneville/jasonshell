import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { createRawSnippet, tick } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import {
  Button, Checkbox, EmptyState, IconButton, InlineStatus, Input, PanelHeader, SearchField, Select, Skeleton, Spinner, Switch, Tabs, Textarea
} from '../../src/ui';
import { scrollTopForRow, virtualWindow } from '../../src/ui/virtualWindow';
import { panelEnter } from '../../src/ui/panelMotion';
import BoundHost from './ui-kit-bound-host.svelte';
import ElementHost from './ui-kit-element-host.svelte';
import MenuHost from './ui-kit-menu-host.svelte';
import TooltipHost from './ui-kit-tooltip-host.svelte';
import VirtualListHost from './ui-kit-virtual-list-host.svelte';

const text = (value: string) => createRawSnippet(() => ({ render: () => `<span>${value}</span>` }));

describe('Button', () => {
  it('is a native type=button that passes rest attributes and handlers through', async () => {
    const onclick = vi.fn();
    const onkeydown = vi.fn();
    render(Button, { variant: 'primary', size: 'lg', class: 'extra', 'data-path': 'x', onclick, onkeydown, children: text('Save') } as never);
    const button = screen.getByRole('button', { name: 'Save' });
    expect(button).toMatchObject({ tagName: 'BUTTON', type: 'button' });
    expect(button.dataset).toMatchObject({ variant: 'primary', size: 'lg', path: 'x' });
    expect([...button.classList]).toEqual(expect.arrayContaining(['js-button', 'extra']));
    button.focus();
    await userEvent.keyboard('{Enter}');
    expect(onkeydown).toHaveBeenCalled();
    expect(onclick).toHaveBeenCalledTimes(1);
  });

  it('busy keeps focus, announces itself and swallows activation and form submission', async () => {
    const onclick = vi.fn();
    const view = render(Button, { busy: true, type: 'submit', onclick, children: text('Saving') } as never);
    const button = screen.getByRole('button', { name: 'Saving' });
    expect(button.getAttribute('aria-busy')).toBe('true');
    expect(button.getAttribute('aria-disabled')).toBe('true');
    expect((button as HTMLButtonElement).disabled).toBe(false);
    button.focus();
    expect(await fireEvent.click(button)).toBe(false);
    expect(onclick).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(button);
    expect(button.querySelector('.js-spinner')).not.toBeNull();
    await view.rerender({ busy: false } as never);
    expect(button.hasAttribute('aria-busy')).toBe(false);
    await userEvent.click(button);
    expect(onclick).toHaveBeenCalledTimes(1);
  });

  it('disabled is native and not activatable', async () => {
    const onclick = vi.fn();
    render(Button, { disabled: true, onclick, children: text('Run') } as never);
    await userEvent.click(screen.getByRole('button', { name: 'Run' }));
    expect(onclick).not.toHaveBeenCalled();
  });
});

describe('IconButton', () => {
  it('is named by its required label, with the glyph hidden', () => {
    render(IconButton, { label: 'Close panel', icon: 'close' });
    const button = screen.getByRole('button', { name: 'Close panel' });
    expect(button.querySelector('svg')?.getAttribute('aria-hidden')).toBe('true');
    expect(button.classList.contains('js-button--icon')).toBe(true);
    // The default tooltip repeats the name, so it must not also be the description.
    expect(button.hasAttribute('aria-describedby')).toBe(false);
  });

  it('describes itself only when the tooltip adds information, and can opt out', async () => {
    const view = render(IconButton, { label: 'Refresh', icon: 'refresh', tooltip: 'Refresh (F5)' });
    const button = screen.getByRole('button', { name: 'Refresh' });
    const tooltip = document.getElementById(button.getAttribute('aria-describedby')!);
    expect(tooltip?.getAttribute('role')).toBe('tooltip');
    expect(tooltip?.textContent).toBe('Refresh (F5)');
    await view.rerender({ tooltip: '' });
    expect(document.querySelector('[role="tooltip"]')).toBeNull();
    expect(screen.getByRole('button', { name: 'Refresh' })).toBe(button);
  });
});

it('every bind:element accepts a ref that starts undefined, including the ContextMenu shells', async () => {
  const onready = vi.fn();
  render(ElementHost, { onready });
  await waitFor(() => expect(onready.mock.lastCall?.[0]).toEqual(
    ['button', 'contextMenu', 'contextMenuItem', 'iconButton', 'input', 'menu', 'menuItem', 'searchField', 'textarea', 'virtualList']
  ));
});

describe('fields', () => {
  it('Input ties label, hint and error to the control', async () => {
    const view = render(Input, { label: 'Name', hint: 'Shown in the bar', value: 'a' });
    const input = screen.getByLabelText('Name') as HTMLInputElement;
    expect(document.getElementById(input.getAttribute('aria-describedby')!)?.textContent).toBe('Shown in the bar');
    await view.rerender({ error: 'Required' });
    expect(input.getAttribute('aria-invalid')).toBe('true');
    expect(input.getAttribute('aria-describedby')!.split(' ').map((id) => document.getElementById(id)?.textContent)).toEqual(['Shown in the bar', 'Required']);
    expect(screen.getByRole('alert').textContent).toBe('Required');
  });

  it('Input keeps a caller description and forwards typing', async () => {
    const oninput = vi.fn();
    render(Input, { 'aria-label': 'Path', 'aria-describedby': 'external', oninput });
    const input = screen.getByRole('textbox', { name: 'Path' });
    await userEvent.type(input, 'C:');
    expect((input as HTMLInputElement).value).toBe('C:');
    expect(oninput).toHaveBeenCalledTimes(2);
    expect(input.getAttribute('aria-describedby')).toBe('external');
  });

  it('Textarea is labelled and can be disabled', () => {
    render(Textarea, { label: 'Notes', disabled: true, rows: 5 });
    const area = screen.getByLabelText('Notes') as HTMLTextAreaElement;
    expect([area.tagName, area.disabled, area.rows]).toEqual(['TEXTAREA', true, 5]);
  });

  it('SearchField clears, reports it and returns focus to the input', async () => {
    const onclear = vi.fn();
    render(SearchField, { label: 'Search files', value: 'abc', onclear });
    const input = screen.getByRole('searchbox', { name: 'Search files' }) as HTMLInputElement;
    await userEvent.click(screen.getByRole('button', { name: 'Clear search' }));
    expect(onclear).toHaveBeenCalledTimes(1);
    expect(input.value).toBe('');
    await waitFor(() => expect(document.activeElement).toBe(input));
    expect(screen.queryByRole('button', { name: 'Clear search' })).toBeNull();
  });

  it('Select offers a combobox, or a native list box on request', async () => {
    const options = [{ value: 'a', label: 'Alpha' }, { value: 'b', label: 'Beta' }];
    const onchange = vi.fn();
    const view = render(Select, { label: 'Pick', value: 'a', options, onchange });
    expect(screen.getByRole('combobox', { name: 'Pick' }).textContent).toContain('Alpha');
    view.unmount();
    render(Select, { native: true, label: 'Pick', value: 'a', options, onchange });
    const select = screen.getByLabelText('Pick') as HTMLSelectElement;
    expect(select.tagName).toBe('SELECT');
    await userEvent.selectOptions(select, 'b');
    expect(onchange).toHaveBeenCalledWith('b');
    await waitFor(() => expect(select.value, 'the parent has not accepted it').toBe('a'));
  });

  it('themed Select forwards id, name, description and disabled to its trigger', async () => {
    const options = [{ value: 'a', label: 'Alpha' }];
    render(Select, { id: 'pick', 'aria-label': 'Pick one', 'aria-describedby': 'why', disabled: true, value: 'a', options });
    const trigger = screen.getByRole('combobox', { name: 'Pick one' }) as HTMLButtonElement;
    expect([trigger.id, trigger.disabled, trigger.getAttribute('aria-describedby')]).toEqual(['pick', true, 'why']);
    await userEvent.click(trigger);
    expect(trigger.getAttribute('aria-expanded')).toBe('false');
  });

  it('without onchange, Switch, Checkbox, Tabs and Select write through bind:', async () => {
    render(BoundHost);
    await userEvent.click(screen.getByRole('switch', { name: 'Bound switch' }));
    await userEvent.click(screen.getByRole('checkbox', { name: 'Bound checkbox' }));
    await userEvent.click(screen.getByRole('tab', { name: 'Two' }));
    await userEvent.selectOptions(screen.getByLabelText('Bound select'), 'b');
    expect(screen.getByRole('status').textContent).toBe('true true two b');
  });
});

describe('Checkbox and Switch', () => {
  it('Checkbox is a native checkbox named by its label, with a mixed state', async () => {
    const onchange = vi.fn();
    const view = render(Checkbox, { label: 'Wrap lines', onchange });
    const box = screen.getByRole('checkbox', { name: 'Wrap lines' }) as HTMLInputElement;
    await userEvent.click(screen.getByText('Wrap lines'));
    expect(onchange).toHaveBeenLastCalledWith(true);
    await waitFor(() => expect(box.checked, 'the parent has not accepted it').toBe(false));
    await view.rerender({ checked: true });
    expect(box.checked).toBe(true);
    await view.rerender({ indeterminate: true });
    expect(box.indeterminate).toBe(true);
    await view.rerender({ disabled: true });
    expect(box.disabled).toBe(true);
  });

  it('Switch toggles by keyboard and exposes aria-checked, or aria-pressed for older surfaces', async () => {
    const onchange = vi.fn();
    const view = render(Switch, { label: 'Show seconds', onchange });
    const control = screen.getByRole('switch', { name: 'Show seconds' });
    expect(control.getAttribute('aria-checked')).toBe('false');
    control.focus();
    await userEvent.keyboard(' ');
    expect(onchange).toHaveBeenLastCalledWith(true);
    expect(control.getAttribute('aria-checked'), 'the parent has not accepted it yet').toBe('false');
    await view.rerender({ checked: true });
    expect(control.getAttribute('aria-checked')).toBe('true');
    view.unmount();
    render(Switch, { label: 'Dense', semantics: 'toggle', checked: true, disabled: true, onchange });
    const toggle = screen.getByRole('button', { name: 'Dense', pressed: true });
    onchange.mockClear();
    await userEvent.click(toggle);
    expect(onchange).not.toHaveBeenCalled();
  });
});

describe('Tabs', () => {
  const tabs = [{ id: 'a', label: 'Alpha' }, { id: 'b', label: 'Beta', disabled: true }, { id: 'c', label: 'Gamma' }];
  const selected = () => screen.getAllByRole('tab').filter((tab) => tab.getAttribute('aria-selected') === 'true').map((tab) => tab.textContent);

  it('roves, wraps, skips disabled tabs and keeps one tab stop', async () => {
    const onchange = vi.fn((value: string) => view.rerender({ value } as never));
    const view = render(Tabs, { label: 'Views', tabs, value: 'a', onchange, tabId: (id: string) => `tab-${id}`, panelId: (id: string) => `panel-${id}` } as never);
    expect(screen.getByRole('tablist', { name: 'Views' }).getAttribute('aria-orientation')).toBe('horizontal');
    const first = screen.getByRole('tab', { name: 'Alpha' });
    expect([first.id, first.getAttribute('aria-controls')]).toEqual(['tab-a', 'panel-a']);
    first.focus();
    await userEvent.keyboard('{ArrowRight}');
    expect(document.activeElement?.textContent).toBe('Gamma');
    expect(selected()).toEqual(['Gamma']);
    await userEvent.keyboard('{ArrowRight}');
    expect(selected()).toEqual(['Alpha']);
    await userEvent.keyboard('{End}{Home}{ArrowUp}');
    expect(selected()).toEqual(['Alpha']);
    expect(onchange.mock.calls.flat()).toEqual(['c', 'a', 'c', 'a']);
    expect(screen.getAllByRole('tab').filter((tab) => tab.tabIndex === 0)).toHaveLength(1);
  });

  it('is controlled with onchange: a refused change is not shown', async () => {
    const onchange = vi.fn();
    const view = render(Tabs, { label: 'Views', tabs, value: 'a', onchange } as never);
    await userEvent.click(screen.getByRole('tab', { name: 'Gamma' }));
    expect(onchange).toHaveBeenCalledWith('c');
    expect(selected()).toEqual(['Alpha']);
    await view.rerender({ value: 'c' } as never);
    expect(selected()).toEqual(['Gamma']);
  });

  it('manual activation moves focus without selecting; vertical uses vertical arrows', async () => {
    const onchange = vi.fn();
    render(Tabs, { label: 'Views', tabs, value: 'a', activation: 'manual', orientation: 'vertical', onchange } as never);
    screen.getByRole('tab', { name: 'Alpha' }).focus();
    await userEvent.keyboard('{ArrowRight}');
    expect(document.activeElement?.textContent).toBe('Alpha');
    await userEvent.keyboard('{ArrowDown}');
    expect(document.activeElement?.textContent).toBe('Gamma');
    expect(onchange).not.toHaveBeenCalled();
    await userEvent.keyboard('{Enter}');
    expect(onchange).toHaveBeenCalledWith('c');
  });
});

describe('Menu', () => {
  async function open(props: Record<string, unknown> = {}) {
    const onpick = vi.fn();
    const onclose = vi.fn();
    render(MenuHost, { onpick, onclose, ...props } as never);
    const trigger = screen.getByRole('button', { name: 'Open' });
    trigger.focus();
    await userEvent.click(trigger);
    const menu = await screen.findByRole('menu', { name: 'Actions' });
    await waitFor(() => expect(menu.contains(document.activeElement)).toBe(true));
    return { onpick, onclose, trigger, menu };
  }
  const focused = () => document.activeElement?.querySelector('.js-menu__label')?.textContent?.trim();

  it('focuses the first enabled item, roves with wrap and skips disabled rows', async () => {
    const { menu } = await open();
    expect(focused()).toBe('Copy');
    await userEvent.keyboard('{ArrowDown}');
    expect(focused()).toBe('Cut');
    await userEvent.keyboard('{ArrowDown}');
    expect(focused()).toBe('Delete');
    await userEvent.keyboard('{ArrowDown}');
    expect(focused()).toBe('More');
    await userEvent.keyboard('{ArrowDown}');
    expect(focused()).toBe('Copy');
    await userEvent.keyboard('{ArrowUp}{Home}{End}');
    expect(focused()).toBe('More');
    expect(within(menu).getAllByRole('menuitem').filter((item) => item.tabIndex === 0)).toHaveLength(1);
    expect(within(menu).getByRole('separator')).toBeTruthy();
  });

  it('typeahead jumps, cycles one letter, and matches a typed prefix', async () => {
    await open();
    await userEvent.keyboard('d');
    expect(focused()).toBe('Delete');
    await new Promise((resolve) => setTimeout(resolve, 550));
    await userEvent.keyboard('c');
    expect(focused()).toBe('Copy');
    await userEvent.keyboard('c');
    expect(focused()).toBe('Cut');
    await new Promise((resolve) => setTimeout(resolve, 550));
    await userEvent.keyboard('cu');
    expect(focused()).toBe('Cut');
    await new Promise((resolve) => setTimeout(resolve, 550));
    await userEvent.keyboard('z');
    expect(focused()).toBe('Cut');
  });

  it('Escape closes once, returns focus and does not reach the surface', async () => {
    const { onclose, trigger } = await open();
    const surface = vi.fn();
    document.addEventListener('keydown', surface);
    await userEvent.keyboard('{Escape}');
    document.removeEventListener('keydown', surface);
    expect(onclose.mock.calls).toEqual([['escape']]);
    expect(surface).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(trigger);
    expect(screen.queryByRole('menu')).toBeNull();
  });

  it('selecting activates, closes and returns focus', async () => {
    const { onpick, onclose, trigger } = await open();
    await userEvent.keyboard('{ArrowDown}{Enter}');
    expect(onpick).toHaveBeenCalledWith('Cut');
    expect(onclose).toHaveBeenCalledWith('select');
    expect(document.activeElement).toBe(trigger);
  });

  it('an outside pointer closes without stealing focus; inside does not close', async () => {
    const { onclose, menu, trigger } = await open();
    await fireEvent.pointerDown(menu);
    expect(onclose).not.toHaveBeenCalled();
    const outside = screen.getByRole('button', { name: 'Elsewhere' });
    outside.focus();
    await fireEvent.pointerDown(outside);
    expect(onclose).toHaveBeenCalledWith('outside');
    await tick();
    expect(document.activeElement).not.toBe(trigger);
  });

  it('opens a submenu with ArrowRight, backs out with ArrowLeft and closes the whole menu on select', async () => {
    const { onpick, onclose, menu } = await open();
    await userEvent.keyboard('{End}');
    const parent = document.activeElement as HTMLElement;
    expect(parent.getAttribute('aria-haspopup')).toBe('menu');
    await userEvent.keyboard('{ArrowRight}');
    const submenu = await screen.findByRole('menu', { name: 'More actions' });
    await waitFor(() => expect(submenu.contains(document.activeElement)).toBe(true));
    expect(parent.getAttribute('aria-expanded')).toBe('true');
    await userEvent.keyboard('{ArrowLeft}');
    await waitFor(() => expect(document.activeElement).toBe(parent));
    expect(onclose).not.toHaveBeenCalled();
    await userEvent.keyboard('{ArrowRight}');
    await waitFor(() => expect(focused()).toBe('Rename'));
    await userEvent.keyboard('{Enter}');
    expect(onpick).toHaveBeenCalledWith('Rename');
    expect(onclose).toHaveBeenCalledWith('select');
    expect(menu.isConnected).toBe(false);
  });

  it('manual menus leave focus, keys and dismissal to their owner', async () => {
    const onclose = vi.fn();
    render(MenuHost, { onclose, onpick: vi.fn(), keyboard: 'manual' } as never);
    await userEvent.click(screen.getByRole('button', { name: 'Open' }));
    const menu = await screen.findByRole('menu', { name: 'Actions' });
    expect(menu.contains(document.activeElement)).toBe(false);
    await fireEvent.keyDown(menu, { key: 'Escape' });
    await fireEvent.pointerDown(document.body);
    expect(onclose).not.toHaveBeenCalled();
  });
});

describe('Tooltip', () => {
  it('describes its trigger and opens on focus, then closes on Escape', async () => {
    render(TooltipHost);
    const trigger = screen.getByRole('button', { name: 'Pin' });
    const tip = document.getElementById(trigger.getAttribute('aria-describedby')!)!;
    expect(tip.textContent).toBe('Pin to the top bar');
    expect(tip.hasAttribute('data-open')).toBe(false);
    trigger.focus();
    await waitFor(() => expect(tip.hasAttribute('data-open')).toBe(true));
    await userEvent.keyboard('{Escape}');
    await waitFor(() => expect(tip.hasAttribute('data-open')).toBe(false));
  });
});

describe('feedback', () => {
  it('Spinner is silent unless it is the only label', async () => {
    const view = render(Spinner);
    expect(view.container.querySelector('svg')?.getAttribute('aria-hidden')).toBe('true');
    await view.rerender({ label: 'Loading' });
    expect(screen.getByRole('img', { name: 'Loading' })).toBeTruthy();
  });

  it('Skeleton is decorative', () => {
    const view = render(Skeleton, { lines: 3 });
    const skeleton = view.container.querySelector('.js-skeleton')!;
    expect(skeleton.getAttribute('aria-hidden')).toBe('true');
    expect(skeleton.children).toHaveLength(3);
  });

  it('InlineStatus announces errors assertively and everything else politely', async () => {
    const view = render(InlineStatus, { tone: 'loading', children: text('Loading…') });
    expect(screen.getByRole('status').textContent).toContain('Loading…');
    await view.rerender({ tone: 'error', children: text('Failed') });
    expect(screen.getByRole('alert').textContent).toContain('Failed');
  });

  it('EmptyState renders title, description and actions', () => {
    render(EmptyState, { title: 'No files', description: 'Drop some here', actions: text('Browse') });
    for (const copy of ['No files', 'Drop some here', 'Browse']) expect(screen.getByText(copy)).toBeTruthy();
  });

  it('PanelHeader exposes a heading, actions and a labelled close', async () => {
    const onclose = vi.fn();
    render(PanelHeader, { title: 'Settings', titleId: 'settings-title', level: 1, closeLabel: 'Close settings', onclose, actions: text('Extra') });
    expect(screen.getByRole('heading', { level: 1, name: 'Settings' }).id).toBe('settings-title');
    await userEvent.click(screen.getByRole('button', { name: 'Close settings' }));
    expect(onclose).toHaveBeenCalledWith();
  });
});

describe('VirtualList', () => {
  it('windows rows with overscan and clamps a stale offset after filtering', () => {
    expect(virtualWindow(0, 20, 0, 100)).toEqual({ start: 0, end: 0, total: 0 });
    expect(virtualWindow(3, 20, 0, 100)).toEqual({ start: 0, end: 3, total: 60 });
    expect(virtualWindow(1000, 20, 400, 100, 2)).toEqual({ start: 18, end: 27, total: 20_000 });
    expect(virtualWindow(10, 20, 9_000, 100, 0)).toEqual({ start: 5, end: 10, total: 200 });
    expect([scrollTopForRow(0, 20, 50, 100), scrollTopForRow(9, 20, 0, 100), scrollTopForRow(3, 20, 20, 100)]).toEqual([0, 100, 20]);
  });

  it('renders only the window, positions by index, keeps list semantics and follows scroll', async () => {
    const view = render(VirtualListHost);
    const list = screen.getByRole('list', { name: 'Rows' });
    expect(within(list).getAllByRole('listitem').length).toBeLessThan(30);
    expect(view.container.querySelector<HTMLElement>('.js-virtual-list__canvas')!.style.height).toBe('20000px');
    list.scrollTop = 10_000;
    await fireEvent.scroll(list);
    const row = within(list).getByText('Row 500').closest<HTMLElement>('[role="listitem"]')!;
    expect(row.getAttribute('aria-posinset')).toBe('501');
    expect(row.getAttribute('aria-setsize')).toBe('1000');
    expect(row.style.transform).toBe('translateY(10000px)');
    expect(within(list).queryByText('Row 0')).toBeNull();
    await userEvent.click(screen.getByRole('button', { name: 'Go to last' }));
    expect(within(list).getByText('Row 999')).toBeTruthy();
  });
});

describe('panelEnter', () => {
  it('animates when shown, and not at all for reduced motion', () => {
    const element = document.createElement('div');
    const animate = vi.fn();
    element.animate = animate;
    const detach = panelEnter()(element);
    expect(animate).toHaveBeenCalledTimes(1);
    document.dispatchEvent(new Event('visibilitychange'));
    expect(animate).toHaveBeenCalledTimes(2);
    vi.stubGlobal('matchMedia', (media: string) => ({ matches: media.includes('reduce'), media }));
    document.dispatchEvent(new Event('visibilitychange'));
    detach();
    expect(animate).toHaveBeenCalledTimes(2);
  });
});
