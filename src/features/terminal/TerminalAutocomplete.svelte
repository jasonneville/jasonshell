<script lang="ts">
  import type { TerminalPanelController } from './TerminalPanelController.svelte';
  import type { TerminalSuggestionKind } from './terminalAutocomplete';

  let { controller }: { controller: TerminalPanelController } = $props();

  const KIND_TAG: Record<TerminalSuggestionKind, string> = { history: 'history', command: 'command', directory: 'folder' };
  const GAP = 4;
  const listId = `terminal-autocomplete-${Math.random().toString(36).slice(2, 8)}`;

  const suggestions = $derived(controller.suggestions);
  const highlighted = $derived(controller.suggestionIndex);
  const input = $derived(controller.ui.suggestionInput);

  let listbox = $state<HTMLDivElement | null>(null);
  let placement = $state<{ left: number; top: number; maxWidth: number; above: boolean } | null>(null);

  /** Length of the option's leading text that matches the typed line (case-insensitive), for emphasis. */
  function matchLength(text: string): number {
    const typed = input.trimStart();
    return typed && text.toLowerCase().startsWith(typed.toLowerCase()) ? typed.length : 0;
  }

  /**
   * Anchors the list under the start of the typed text on the cursor row of the active pane, flips it above
   * when there is more room there, and clamps it inside the pane. Cell size comes from the rendered xterm
   * screen (cols x rows); without a measurable screen the list simply sits clamped at the pane's corner.
   */
  function measure(node: HTMLDivElement): void {
    const runtime = controller.activeRuntime;
    const host = runtime?.host;
    const container = node.offsetParent instanceof HTMLElement ? node.offsetParent : node.parentElement;
    if (!runtime || !host || !container) {
      placement = null;
      return;
    }
    const origin = container.getBoundingClientRect();
    const pane = host.getBoundingClientRect();
    const screen = (host.querySelector('.xterm-screen') as HTMLElement | null)?.getBoundingClientRect() ?? pane;
    const terminal = runtime.terminal;
    const cols = terminal?.cols ?? 0;
    const rows = terminal?.rows ?? 0;
    const fontSize = controller.fontSize;
    const cellWidth = cols > 0 && screen.width > 0 ? screen.width / cols : fontSize * 0.6;
    const cellHeight = rows > 0 && screen.height > 0 ? screen.height / rows : fontSize * 1.2;
    const cursor = runtime.cursorCell() ?? { column: 0, row: 0 };
    const startColumn = Math.max(0, cursor.column - runtime.currentInputText.length);

    const paneLeft = pane.left - origin.left;
    const paneTop = pane.top - origin.top;
    const width = node.offsetWidth;
    const height = node.offsetHeight;
    const rowTop = screen.top - origin.top + cursor.row * cellHeight;
    const below = rowTop + cellHeight + GAP;
    const roomBelow = paneTop + pane.height - below;
    const roomAbove = rowTop - GAP - paneTop;
    const above = height > roomBelow && roomAbove > roomBelow;
    const rawTop = above ? rowTop - GAP - height : below;
    const rawLeft = screen.left - origin.left + startColumn * cellWidth;
    placement = {
      left: Math.max(paneLeft, Math.min(rawLeft, paneLeft + pane.width - width)),
      top: Math.max(paneTop, Math.min(rawTop, paneTop + pane.height - height)),
      maxWidth: Math.max(0, pane.width),
      above
    };
  }

  // Chromium can fire a mousemove when the list appears under a resting pointer; only a pointer that actually
  // moved may highlight, or a plain Enter would accept instead of running the typed line.
  let lastPointer: { x: number; y: number } | null = null;
  function pointerMoved(event: MouseEvent): boolean {
    const moved = lastPointer === null || event.clientX !== lastPointer.x || event.clientY !== lastPointer.y;
    lastPointer = { x: event.clientX, y: event.clientY };
    return moved;
  }
  // Bubble phase, so an option sees the previous position before this records the new one.
  const rememberPointer = (event: MouseEvent) => { lastPointer = { x: event.clientX, y: event.clientY }; };

  // Focus stays in xterm, so its helper textarea points assistive tech at the list and the highlighted option.
  $effect(() => {
    const open = suggestions.length > 0;
    const index = highlighted;
    const runtime = controller.activeRuntime;
    const textarea = open
      ? ((runtime?.terminal as { textarea?: HTMLTextAreaElement } | null)?.textarea ?? runtime?.host?.querySelector('textarea') ?? null)
      : null;
    if (!textarea) return;
    textarea.setAttribute('aria-controls', listId);
    textarea.setAttribute('aria-autocomplete', 'list');
    if (index >= 0) textarea.setAttribute('aria-activedescendant', `${listId}-${index}`);
    else textarea.removeAttribute('aria-activedescendant');
    return () => {
      textarea.removeAttribute('aria-controls');
      textarea.removeAttribute('aria-autocomplete');
      textarea.removeAttribute('aria-activedescendant');
    };
  });

  // DOM measurement is the external sync here: rerun when the list, its contents or the typed line change.
  $effect(() => {
    const node = listbox;
    void suggestions;
    void input;
    void controller.fontSize;
    if (node) measure(node);
  });
</script>

<svelte:window onmousemove={rememberPointer} />

{#if suggestions.length}
  <!-- Focus stays in xterm: the terminal key handler drives the highlight, the pointer only highlights and accepts. -->
  <div
    bind:this={listbox}
    id={listId}
    class="terminal-autocomplete"
    class:above={placement?.above}
    class:placed={placement !== null}
    role="listbox"
    aria-label="Terminal suggestions"
    tabindex="-1"
    style:left={placement ? `${placement.left}px` : undefined}
    style:top={placement ? `${placement.top}px` : undefined}
    style:max-width={placement ? `${placement.maxWidth}px` : undefined}
    onpointerdown={(event) => event.stopPropagation()}
    onmousedown={(event) => event.preventDefault()}
  >
    {#each suggestions as suggestion, index (suggestion.text)}
      {@const matched = matchLength(suggestion.text)}
      <!-- svelte-ignore a11y_click_events_have_key_events: keyboard selection is routed through the focused terminal. -->
      <div
        id={`${listId}-${index}`}
        class="terminal-autocomplete-option"
        role="option"
        tabindex="-1"
        aria-selected={index === highlighted}
        aria-label={`${suggestion.text}, ${KIND_TAG[suggestion.kind]}`}
        onmousedown={(event) => event.preventDefault()}
        onmousemove={(event) => { if (pointerMoved(event) && index !== highlighted) controller.highlightSuggestion(index); }}
        onclick={() => controller.acceptSuggestion(index)}
      >
        <span class="terminal-autocomplete-text">{#if matched}<span class="terminal-autocomplete-match">{suggestion.text.slice(0, matched)}</span>{/if}{suggestion.text.slice(matched)}</span>
        <span class="terminal-autocomplete-kind" aria-hidden="true">{KIND_TAG[suggestion.kind]}</span>
      </div>
    {/each}
  </div>
{/if}
