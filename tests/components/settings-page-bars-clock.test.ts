// Contract section 6.2 (Bars & clock / Fluent).
import { fireEvent, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { installSettingsIpc, mountSettings, type PageHarness } from '../support/settingsPageHarness';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

let h: PageHarness;
beforeEach(() => { localStorage.clear(); h = installSettingsIpc(undefined, { uiState: true }); });

const TOKENS = ['yyyy', 'yy', 'MMMM', 'MMM', 'MM', 'M', 'dd', 'd', 'EEEE', 'EEE'];

async function open() {
  const mounted = await mountSettings(h);
  await mounted.go('Bars & clock');
  const page = mounted.page('bars-clock');
  return { ...mounted, page };
}
const dateInput = (page: HTMLElement) => within(page).getByRole('textbox', { name: 'Date format' }) as HTMLInputElement;
const expander = (page: HTMLElement, name: string) => within(page).getAllByRole('button').find((button) => button.hasAttribute('aria-expanded') && button.textContent!.trim().startsWith(name))!;

describe('Bars & clock page (6.2)', () => {
  it('shows a large Clock preview hero with the time and date previews', async () => {
    const { page } = await open();
    const hero = within(page).getByLabelText('Clock preview');
    expect(hero.textContent!.trim().length).toBeGreaterThan(0);
    expect(hero.querySelectorAll('strong, span').length).toBeGreaterThanOrEqual(2);
  });

  it('the Date format expander is a disclosure button with aria-expanded holding the input, presets and token chips', async () => {
    const { page } = await open();
    const expandable = expander(page, 'Date format');
    expect(expandable).toBeTruthy();
    if (expandable.getAttribute('aria-expanded') === 'false') await fireEvent.click(expandable);
    expect(expandable.getAttribute('aria-expanded')).toBe('true');
    expect(dateInput(page)).toBeTruthy();
    expect(within(page).getByRole('radiogroup', { name: 'Date format examples' })).toBeTruthy();
    for (const token of TOKENS) expect(within(page).getByRole('button', { name: `Insert ${token}` }), token).toBeTruthy();
    expect(within(page).getAllByRole('button', { name: /^Insert / })).toHaveLength(TOKENS.length);
  });

  it('collapsing the Date format expander hides its controls from assistive tech', async () => {
    const { page } = await open();
    const expandable = expander(page, 'Date format');
    if (expandable.getAttribute('aria-expanded') === 'false') await fireEvent.click(expandable);
    await fireEvent.click(expandable);
    expect(expandable.getAttribute('aria-expanded')).toBe('false');
    expect(within(page).queryByRole('button', { name: 'Insert yyyy' })).toBeNull();
  });

  it('an Insert chip appends its token to the date format and saves the preference', async () => {
    const { page } = await open();
    const expandable = expander(page, 'Date format');
    if (expandable.getAttribute('aria-expanded') === 'false') await fireEvent.click(expandable);
    const before = dateInput(page).value;
    await fireEvent.click(within(page).getByRole('button', { name: 'Insert yyyy' }));
    await waitFor(() => expect(dateInput(page).value).toBe(`${before}yyyy`));
    await fireEvent.click(within(page).getByRole('button', { name: 'Insert MMM' }));
    await waitFor(() => expect(dateInput(page).value).toBe(`${before}yyyyMMM`));
    // The chip uses the preference update path: Rust's UI-state store receives the new format.
    await waitFor(() => expect(JSON.stringify(h.ui!.value('preferences'))).toContain(`${before}yyyyMMM`));
  });

  it('keeps the 24-hour time and Show seconds toggles with unchanged names', async () => {
    const { page } = await open();
    expect(within(page).getByRole('switch', { name: '24-hour time' })).toBeTruthy();
    expect(within(page).getByRole('switch', { name: 'Show seconds' })).toBeTruthy();
  });

  it('has a Shell bars expander holding the shell bar controls', async () => {
    const { page } = await open();
    const expandable = expander(page, 'Shell bars');
    expect(expandable).toBeTruthy();
    if (expandable.getAttribute('aria-expanded') === 'false') await fireEvent.click(expandable);
    expect(expandable.getAttribute('aria-expanded')).toBe('true');
    expect(within(page).getByRole('switch', { name: /Lock top bar/ })).toBeTruthy();
    expect(within(page).getByRole('switch', { name: /Lock bottom bar/ })).toBeTruthy();
  });
});
