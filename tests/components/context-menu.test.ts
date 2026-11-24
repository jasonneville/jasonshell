import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, it, vi } from 'vitest';
import Host from './context-menu-host.svelte';

function mount() {
  const onOpen = vi.fn();
  const onDelete = vi.fn();
  const onKeydown = vi.fn();
  render(Host, { onOpen, onDelete, onKeydown });
  return { onOpen, onDelete, onKeydown };
}

it('exposes a labelled menu with menuitems and a separator', () => {
  mount();
  const menu = screen.getByRole('menu', { name: 'File actions' });
  expect(menu.contains(screen.getByRole('separator'))).toBe(true);
  expect(screen.getAllByRole('menuitem').map((item) => item.textContent?.trim())).toEqual(['Open', 'Delete', 'Unavailable']);
});

it('invokes only the clicked item handler', async () => {
  const { onOpen, onDelete } = mount();
  await fireEvent.click(screen.getByRole('menuitem', { name: 'Open' }));
  expect(onOpen).toHaveBeenCalledTimes(1);
  expect(onDelete).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByRole('menuitem', { name: 'Delete' }));
  expect(onDelete).toHaveBeenCalledTimes(1);
});

it('disabled items are inert', async () => {
  const { onOpen, onDelete } = mount();
  const disabled = screen.getByRole('menuitem', { name: 'Unavailable' }) as HTMLButtonElement;
  expect(disabled.disabled).toBe(true);
  await fireEvent.click(disabled);
  expect(onOpen).not.toHaveBeenCalled();
  expect(onDelete).not.toHaveBeenCalled();
});

it('forwards keyboard events to the consumer and items are real buttons', async () => {
  const { onKeydown } = mount();
  const menu = screen.getByRole('menu', { name: 'File actions' });
  await fireEvent.keyDown(menu, { key: 'ArrowDown' });
  expect(onKeydown).toHaveBeenCalledTimes(1);
  expect((onKeydown.mock.calls[0][0] as KeyboardEvent).key).toBe('ArrowDown');
  for (const item of screen.getAllByRole('menuitem')) expect(item.tagName).toBe('BUTTON');
});
