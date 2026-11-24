import { render, screen } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { createRawSnippet } from 'svelte';
import { expect, it, vi } from 'vitest';

const built = vi.hoisted(() => ({ count: 0 }));
vi.mock('melt/builders', async (original) => {
  const builders = await original<typeof import('melt/builders')>();
  return {
    ...builders,
    Tooltip: class extends builders.Tooltip {
      constructor(...args: ConstructorParameters<typeof builders.Tooltip>) {
        super(...args);
        built.count += 1;
      }
    }
  };
});
const { Button } = await import('../../src/ui');

it('Button builds no tooltip until it has text, then keeps the same focused element', async () => {
  const onclick = vi.fn();
  const children = createRawSnippet(() => ({ render: () => '<span>Run</span>' }));
  const view = render(Button, { onclick, children } as never);
  const button = screen.getByRole('button', { name: 'Run' });
  button.focus();
  await userEvent.keyboard('{Enter}');
  expect(onclick).toHaveBeenCalledTimes(1);
  expect(built.count).toBe(0);
  await view.rerender({ tooltip: 'Run the command' } as never);
  expect(built.count).toBe(1);
  expect(document.activeElement).toBe(button);
  expect(document.getElementById(button.getAttribute('aria-describedby')!)?.textContent).toBe('Run the command');
  await view.rerender({ tooltip: 'Run it again' } as never);
  expect(built.count, 'changing the text reuses the builder').toBe(1);
  await view.rerender({ tooltip: '' } as never);
  expect(document.querySelector('[role="tooltip"]')).toBeNull();
  expect(button.hasAttribute('aria-describedby')).toBe(false);
  expect(document.activeElement).toBe(button);
});
