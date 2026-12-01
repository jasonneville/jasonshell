import { searchSettings, type SettingsSearchResult } from '../settingsRegistry';

/**
 * Title-bar search state shared by the field (in the title bar) and the results sheet (in the content column).
 * The sheet shows while focus is in the field or the sheet, and keeps showing a non-empty query until the
 * pointer goes elsewhere.
 */
export class SettingsSearchState {
  query = $state('');
  /** Index into results for aria-activedescendant; -1 when no option is active. */
  activeIndex = $state(-1);
  /** Focus is inside the field or the sheet. */
  focused = $state(false);
  /** Focus is in the field itself. */
  fieldFocused = $state(false);
  /** The pointer went outside: hide a non-empty query's results until the next focus or edit. */
  dismissed = $state(false);

  readonly trimmed = $derived(this.query.trim());
  readonly results: SettingsSearchResult[] = $derived(searchSettings(this.query));
  readonly open = $derived(this.focused || (this.trimmed !== '' && !this.dismissed));
  /** Escape step 1 (contract §3): a query is typed and the field has focus or its results show. */
  readonly clearable = $derived(this.query !== '' && (this.fieldFocused || this.open));

  input(value: string) {
    this.query = value;
    this.activeIndex = -1;
    this.dismissed = false;
  }

  clear() {
    this.input('');
  }

  move(step: 1 | -1) {
    const count = this.results.length;
    if (count === 0) return;
    this.activeIndex = this.activeIndex < 0
      ? (step === 1 ? 0 : count - 1)
      : (this.activeIndex + step + count) % count;
  }
}

export const resultOptionId = (id: string) => `settings-result-${id.replace(/[^\w-]/g, '-')}`;
