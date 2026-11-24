import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import ThemeColorField from '../../src/components/ThemeColorField.svelte';

function mount(overrides: Partial<{ value: string; resolved: string }> = {}) {
  const onChange = vi.fn();
  const onReset = vi.fn();
  const onValidityChange = vi.fn();
  render(ThemeColorField, { label: 'Accent', value: '#336699', resolved: '#336699', onChange, onReset, onValidityChange, ...overrides });
  return { onChange, onReset, onValidityChange };
}

describe('ThemeColorField', () => {
  it('shows the resolved color as hex and alpha percent', () => {
    mount({ resolved: '#33669980' });
    expect((screen.getByLabelText('Accent hex') as HTMLInputElement).value).toBe('#336699');
    expect((screen.getByLabelText('Accent alpha') as HTMLInputElement).value).toBe('50');
  });

  it('parses rgba() resolved colors', () => {
    mount({ resolved: 'rgba(255, 0, 0, 0.5)' });
    expect((screen.getByLabelText('Accent hex') as HTMLInputElement).value).toBe('#ff0000');
    expect((screen.getByLabelText('Accent alpha') as HTMLInputElement).value).toBe('50');
  });

  it('emits an 8-digit color for a valid hex edit, expanding shorthand and keeping alpha', async () => {
    const { onChange, onValidityChange } = mount({ resolved: '#33669980' });
    await fireEvent.input(screen.getByLabelText('Accent hex'), { target: { value: '#abc' } });
    expect(onChange).toHaveBeenLastCalledWith('#aabbcc80');
    expect(onValidityChange).toHaveBeenLastCalledWith(true);
  });

  it('flags invalid hex, keeps the last valid color and reports invalidity', async () => {
    const { onChange, onValidityChange } = mount();
    const hex = screen.getByLabelText('Accent hex') as HTMLInputElement;
    await fireEvent.input(hex, { target: { value: '#12' } });
    expect(hex.getAttribute('aria-invalid')).toBe('true');
    expect(screen.getByText(/Use #RGB/)).toBeTruthy();
    expect(onChange).not.toHaveBeenCalled();
    expect(onValidityChange).toHaveBeenLastCalledWith(false);
    expect(hex.getAttribute('aria-describedby')).toBeTruthy();
  });

  it('applies alpha changes within 0..100 and rejects out of range values', async () => {
    const { onChange, onValidityChange } = mount();
    const alpha = screen.getByLabelText('Accent alpha') as HTMLInputElement;
    await fireEvent.input(alpha, { target: { value: '50' } });
    expect(onChange).toHaveBeenLastCalledWith('#33669980');
    onChange.mockClear();
    await fireEvent.input(alpha, { target: { value: '150' } });
    expect(onChange).not.toHaveBeenCalled();
    expect(alpha.getAttribute('aria-invalid')).toBe('true');
    expect(onValidityChange).toHaveBeenLastCalledWith(false);
  });

  it('reset clears invalid state and calls onReset', async () => {
    const { onReset, onValidityChange } = mount();
    const hex = screen.getByLabelText('Accent hex') as HTMLInputElement;
    await fireEvent.input(hex, { target: { value: 'nope' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Reset Accent' }));
    expect(onReset).toHaveBeenCalledTimes(1);
    expect(onValidityChange).toHaveBeenLastCalledWith(true);
    expect(hex.getAttribute('aria-invalid')).toBe('false');
  });

  it('announces linked variables', () => {
    mount({ value: 'var(--js-color-accent)' });
    expect(screen.getByText(/Linked/)).toBeTruthy();
  });

  it('picker emits the picked hex with the current alpha', async () => {
    const { onChange } = mount({ resolved: '#33669980' });
    await fireEvent.input(screen.getByLabelText('Accent picker'), { target: { value: '#ff0000' } });
    expect(onChange).toHaveBeenLastCalledWith('#ff000080');
  });
});
