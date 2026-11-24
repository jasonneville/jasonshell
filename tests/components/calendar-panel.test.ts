import { fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { tauriMocks } from './setup';
import CalendarPanelSurface from '../../src/components/CalendarPanelSurface.svelte';

const NOW = new Date(2026, 4, 15, 9, 30, 0);

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
  tauriMocks().invoke.mockResolvedValue(undefined);
});
afterEach(() => vi.useRealTimers());

const monthLabel = () => screen.getByRole('grid').getAttribute('aria-label') ?? '';

it('shows the current month and marks today as the current, selected date', () => {
  render(CalendarPanelSurface);
  expect(screen.getByRole('dialog', { name: 'Calendar and time' })).toBeTruthy();
  expect(monthLabel()).toMatch(/May/);
  const today = screen.getAllByRole('button').find((button) => button.getAttribute('aria-current') === 'date');
  expect(today?.textContent?.trim()).toBe('15');
  expect(today?.getAttribute('aria-pressed')).toBe('true');
});

it('navigates by month and year with labelled buttons', async () => {
  render(CalendarPanelSurface);
  await fireEvent.click(screen.getByRole('button', { name: 'Next month' }));
  expect(monthLabel()).toMatch(/June/);
  await fireEvent.click(screen.getByRole('button', { name: 'Previous year' }));
  expect(monthLabel()).toMatch(/2025/);
  await fireEvent.click(screen.getByRole('button', { name: 'Previous month' }));
  expect(monthLabel()).toMatch(/May/);
  await fireEvent.click(screen.getByRole('button', { name: 'Next year' }));
  expect(monthLabel()).toMatch(/2026/);
});

it('selecting a day updates the pressed state', async () => {
  render(CalendarPanelSurface);
  const day = screen.getAllByRole('button').find((button) => button.textContent?.trim() === '20' && button.getAttribute('aria-pressed') === 'false')!;
  await fireEvent.click(day);
  expect(day.getAttribute('aria-pressed')).toBe('true');
});

it('Escape asks the shell to hide the panel; other keys do not', async () => {
  const { invoke } = tauriMocks();
  render(CalendarPanelSurface);
  const dialog = screen.getByRole('dialog', { name: 'Calendar and time' });
  await fireEvent.keyDown(dialog, { key: 'a' });
  expect(invoke).not.toHaveBeenCalled();
  await fireEvent.keyDown(dialog, { key: 'Escape' });
  expect(invoke).toHaveBeenCalledTimes(1);
  expect(invoke.mock.calls[0][0]).toBe('hide_calendar_panel');
});

it('the clock advances with time and the close button hides the panel', async () => {
  const { invoke } = tauriMocks();
  render(CalendarPanelSurface);
  const clock = () => screen.getByRole('dialog').querySelector('header strong')?.textContent;
  const before = clock();
  await vi.advanceTimersByTimeAsync(61_000);
  expect(clock()).not.toBe(before);
  await fireEvent.click(screen.getByRole('button', { name: 'Close calendar' }));
  expect(invoke).toHaveBeenCalledWith('hide_calendar_panel');
});
