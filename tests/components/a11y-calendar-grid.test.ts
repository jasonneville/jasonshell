import { fireEvent, render, screen, within } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { tauriMocks } from './setup';
import CalendarPanelSurface from '../../src/components/CalendarPanelSurface.svelte';

// VIS-15 acceptance: the calendar grid is a valid ARIA grid (grid > row > gridcell/columnheader), every day
// control has an accessible name carrying the full date, today is aria-current="date", and the selected day is
// exposed as selected (aria-selected on the gridcell, or aria-pressed on its button).
const NOW = new Date(2026, 4, 15, 9, 30, 0); // Friday, May 15, 2026

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
  tauriMocks().invoke.mockResolvedValue(undefined);
});
afterEach(() => vi.useRealTimers());

const fullDate = (date: Date) => new Intl.DateTimeFormat(undefined, { weekday: 'long', month: 'long', day: 'numeric', year: 'numeric' }).format(date);
const grid = () => screen.getByRole('grid');
const dayButton = (date: Date) => within(grid()).getByRole('button', { name: new RegExp(fullDate(date).replace(/[.*+?^${}()|[\]\\]/g, '\\$&')) });
const isSelected = (button: HTMLElement) => {
  const cell = button.closest('[role="gridcell"]');
  return cell?.getAttribute('aria-selected') === 'true' || button.getAttribute('aria-selected') === 'true' || button.getAttribute('aria-pressed') === 'true';
};

it('grid owns only rows; every row owns only columnheaders or gridcells; every day button lives in a gridcell', () => {
  render(CalendarPanelSurface);
  const g = grid();
  const rows = [...g.querySelectorAll('[role="row"]')];
  expect(rows.length, 'header row + 4..6 week rows').toBeGreaterThanOrEqual(5);
  expect(rows.length).toBeLessThanOrEqual(7);
  for (const row of rows) {
    const owned = [...row.children].map((child) => child.getAttribute('role'));
    expect(owned.length).toBe(7);
    expect(owned.every((role) => role === 'gridcell' || role === 'columnheader'), `row children roles: ${owned}`).toBe(true);
  }
  // Direct children of the grid are rows (or rowgroups of rows), never bare buttons/cells.
  for (const child of g.children) expect(['row', 'rowgroup']).toContain(child.getAttribute('role'));
  const headerRow = rows[0];
  expect([...headerRow.children].every((cell) => cell.getAttribute('role') === 'columnheader')).toBe(true);
  expect(within(g).getAllByRole('gridcell')).toHaveLength((rows.length - 1) * 7);
  for (const button of within(g).getAllByRole('button')) expect(button.closest('[role="gridcell"]'), 'day button must be inside a gridcell').toBeTruthy();
});

it('every day button is named with its full date, e.g. "Friday, May 15, 2026"', () => {
  render(CalendarPanelSurface);
  const today = dayButton(NOW);
  expect(today.textContent?.trim()).toBe('15');
  expect(today.getAttribute('aria-label') ?? today.textContent).toContain(fullDate(NOW));
  for (const button of within(grid()).getAllByRole('button')) {
    const name = button.getAttribute('aria-label') ?? '';
    expect(name, `day "${button.textContent?.trim()}" has no full-date name`).toMatch(/\b20\d\d\b/);
    expect(name.length).toBeGreaterThan(8);
  }
});

it('today is aria-current="date" exactly once and is also the initially selected day', () => {
  render(CalendarPanelSurface);
  const current = grid().querySelectorAll('[aria-current="date"]');
  expect(current).toHaveLength(1);
  expect(current[0].textContent?.trim()).toBe('15');
  expect(isSelected(dayButton(NOW))).toBe(true);
});

it('selecting another day moves the selected state and keeps today marked current', async () => {
  render(CalendarPanelSurface);
  const other = new Date(2026, 4, 20);
  await fireEvent.click(dayButton(other));
  expect(isSelected(dayButton(other))).toBe(true);
  expect(isSelected(dayButton(NOW))).toBe(false);
  expect(grid().querySelectorAll('[aria-current="date"]')).toHaveLength(1);
  expect(grid().querySelectorAll('[aria-selected="true"]').length + grid().querySelectorAll('button[aria-pressed="true"]').length).toBe(1);
});

it('prev/next month and year controls have accessible names (glyph buttons) and still navigate; grid keeps naming its month', async () => {
  render(CalendarPanelSurface);
  for (const name of ['Previous year', 'Previous month', 'Next month', 'Next year']) {
    const button = screen.getByRole('button', { name });
    expect(button.getAttribute('aria-label') ?? button.textContent).toBeTruthy();
  }
  await fireEvent.click(screen.getByRole('button', { name: 'Next month' }));
  expect(grid().getAttribute('aria-label')).toMatch(/June/);
  expect(within(grid()).getByRole('button', { name: new RegExp(fullDate(new Date(2026, 5, 10))) })).toBeTruthy();
  await fireEvent.click(screen.getByRole('button', { name: 'Previous year' }));
  expect(grid().getAttribute('aria-label')).toMatch(/2025/);
});

it('weekday headers are columnheaders with readable names (not only single letters)', () => {
  render(CalendarPanelSurface);
  const headers = within(grid()).getAllByRole('columnheader');
  expect(headers).toHaveLength(7);
  for (const header of headers) expect((header.getAttribute('aria-label') ?? header.querySelector('abbr')?.getAttribute('title') ?? header.textContent ?? '').trim().length).toBeGreaterThanOrEqual(2);
});
