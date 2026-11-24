import { tick } from 'svelte';
import { createLatest } from '../../lib/latest';
import type { StackPathSuggestion } from '../../lib/stackPopup';
import {
  getNextStackPathCompletionCycleIndex,
  getStackPathAutocompleteQuery,
  getStackPathInlineCompletion
} from './viewModel';
import type { StackBrowserApi } from './stackBrowserApi';
import type { StackPopupCore } from './popupCore.svelte';

/** The path field: draft text, autocomplete suggestions with Tab cycling, and submit. */
export class PathEditController {
  draft = $state('');
  /** The folder path the draft was last synced from; a draft equal to it is "untouched". */
  base = $state('');
  inputFocused = $state(false);
  suggestions = $state.raw<StackPathSuggestion[]>([]);
  cycleIndex = $state(-1);

  inlineCompletion = $derived(
    getStackPathInlineCompletion(this.draft, this.suggestions[this.cycleIndex >= 0 ? this.cycleIndex : 0])
  );

  private readonly suggestionRequests = createLatest();
  private blurResetTimer: number | null = null;

  constructor(private readonly core: StackPopupCore, private readonly api: StackBrowserApi) {}

  dispose(): void {
    this.cancelBlurReset();
  }

  /** Follow the current folder unless the user is mid-edit. Run as a pre-effect by the surface. */
  syncWhenIdle(): void {
    const currentPath = this.core.currentPath;
    if (currentPath !== this.base && (!this.inputFocused || this.draft === this.base)) {
      this.draft = currentPath;
      this.base = currentPath;
    }
  }

  syncToCurrent(): void {
    this.draft = this.core.currentPath;
    this.base = this.core.currentPath;
  }

  reset(): void {
    this.syncToCurrent();
    this.clearSuggestions();
  }

  async submit(): Promise<void> {
    const core = this.core;
    if (core.disposed) return;
    if (core.editorPath) {
      await core.c.exit.request(() => this.submit());
      return;
    }
    this.clearSuggestions();
    const folderPath = this.draft.trim();
    if (!folderPath) {
      this.reset();
      return;
    }
    await core.c.listing.loadTypedFolder(folderPath);
  }

  // ----- input events -----

  handleFocus = (event: FocusEvent & { currentTarget: HTMLInputElement }): void => {
    this.cancelBlurReset();
    this.inputFocused = true;
    void this.refreshFromInput(event.currentTarget);
  };

  handleBlur = (): void => {
    this.inputFocused = false;
    this.scheduleBlurReset();
  };

  handleInput = (event: Event & { currentTarget: HTMLInputElement }): void => {
    void this.refreshFromInput(event.currentTarget);
  };

  handleKeydown = (event: KeyboardEvent): void => {
    event.stopPropagation();
    if (this.inlineCompletion && event.key === 'ArrowRight') {
      event.preventDefault();
      this.acceptInlineCompletion();
      return;
    }
    if (event.key === 'Tab' && !event.shiftKey) {
      const caret = event.currentTarget instanceof HTMLInputElement ? (event.currentTarget.selectionStart ?? this.draft.length) : this.draft.length;
      if (this.suggestions.length || getStackPathAutocompleteQuery(this.draft, caret)) {
        event.preventDefault();
        void this.cycleCompletion(caret);
        return;
      }
    }
    if (event.key === 'Escape') {
      event.preventDefault();
      this.reset();
    }
  };

  // ----- suggestions -----

  async refreshFromInput(input: HTMLInputElement): Promise<void> {
    this.draft = input.value;
    await this.refreshForValue(input.value, input.selectionStart ?? input.value.length);
  }

  async refreshForValue(value: string, caret: number): Promise<boolean> {
    this.draft = value;
    const query = getStackPathAutocompleteQuery(value, caret);
    const token = this.suggestionRequests.begin();
    if (!query) {
      this.clearSuggestions();
      return false;
    }
    this.clearSuggestions(false);
    try {
      const suggestions = await this.api.suggestPaths({ ...query, limit: 20 });
      if (!this.suggestionRequests.isCurrent(token) || value !== this.draft) return false;
      this.cycleIndex = -1;
      this.suggestions = suggestions;
      return suggestions.length > 0;
    } catch {
      if (this.suggestionRequests.isCurrent(token)) this.clearSuggestions();
      return false;
    }
  }

  clearSuggestions(invalidateRequests = true): void {
    this.suggestions = [];
    this.cycleIndex = -1;
    if (invalidateRequests) this.suggestionRequests.retire();
  }

  async cycleCompletion(caret = this.draft.length): Promise<void> {
    if (!this.suggestions.length) {
      const refreshed = await this.refreshForValue(this.draft, caret);
      if (!refreshed) return;
    }
    this.cancelBlurReset();
    // Keep the original suggestion set so repeated Tab walks sibling matches after the draft becomes a full candidate.
    this.cycleIndex = getNextStackPathCompletionCycleIndex(this.draft, this.suggestions, this.cycleIndex);
    const committedPath = this.suggestions[this.cycleIndex].path;
    this.draft = committedPath;
    void this.focusInput(committedPath.length);
  }

  acceptInlineCompletion = (): void => {
    const completion = this.inlineCompletion;
    if (!completion) return;
    this.cancelBlurReset();
    const committedPath = completion.commitPath;
    this.draft = committedPath;
    this.clearSuggestions();
    void this.focusInput(committedPath.length);
    void this.refreshForValue(committedPath, committedPath.length);
  };

  // ----- focus -----

  private scheduleBlurReset(): void {
    this.cancelBlurReset();
    this.blurResetTimer = window.setTimeout(() => {
      this.blurResetTimer = null;
      if (!this.inputFocused) this.reset();
    }, 100);
  }

  private cancelBlurReset(): void {
    if (this.blurResetTimer !== null) {
      window.clearTimeout(this.blurResetTimer);
      this.blurResetTimer = null;
    }
  }

  async focusInput(caret = this.draft.length): Promise<void> {
    await tick();
    const input = this.core.dom.pathInput;
    input?.focus();
    input?.setSelectionRange(caret, caret);
  }
}
