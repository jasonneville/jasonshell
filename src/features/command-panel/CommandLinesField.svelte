<script lang="ts">
  import { flushSync } from 'svelte';
  import { Textarea } from '../../ui';

  type Option = { name: string; label: string };
  let {
    id,
    label,
    value,
    rows,
    placeholder,
    options,
    invalid = false,
    describedBy,
    onchange
  }: {
    id: string;
    label: string;
    value: string;
    rows: number;
    placeholder?: string;
    /** Declared text inputs; secrets are never offered (they are read as ${env:NAME} only). */
    options: readonly Option[];
    invalid?: boolean;
    describedBy?: string;
    onchange: (text: string) => void;
  } = $props();

  let element = $state<HTMLTextAreaElement | null>(null);
  /** The picker is open while the caret sits just after a typed `{` plus a partial name. */
  let picker = $state<{ anchor: number; query: string; active: number } | null>(null);
  const matches = $derived(picker ? options.filter((option) => option.name.startsWith(picker!.query)) : []);
  const listId = $derived(`${id}-picker`);
  const optionId = (name: string) => `${id}-picker-${name}`;

  function close() {
    picker = null;
  }

  function handleInput(event: Event & { currentTarget: HTMLTextAreaElement }) {
    const field = event.currentTarget;
    const text = field.value;
    const caret = field.selectionStart ?? text.length;
    onchange(text);
    const inputType = (event as unknown as InputEvent).inputType ?? 'insertText';
    if (!options.length) { close(); return; }
    if (!picker) {
      // A lone `{` (not the second brace of a literal `{{`) opens the picker.
      if (inputType === 'insertText' && text[caret - 1] === '{' && text[caret - 2] !== '{') picker = { anchor: caret - 1, query: '', active: 0 };
      return;
    }
    const query = text.slice(picker.anchor + 1, caret);
    if (caret <= picker.anchor || text[picker.anchor] !== '{' || !/^[A-Za-z0-9_]*$/u.test(query)) { close(); return; }
    picker = { anchor: picker.anchor, query, active: 0 };
    if (!options.some((option) => option.name.startsWith(query))) close();
  }

  function choose(option: Option) {
    const field = element;
    if (!field || !picker) return;
    const caret = field.selectionStart ?? field.value.length;
    let end = Math.max(caret, picker.anchor + 1);
    // A closing brace already after the caret (`{|}`) is reused rather than doubled.
    if (field.value[end] === '}') end += 1;
    const inserted = `{${option.name}}`;
    const next = field.value.slice(0, picker.anchor) + inserted + field.value.slice(end);
    const position = picker.anchor + inserted.length;
    close();
    onchange(next);
    flushSync();
    field.value = next;
    field.focus();
    field.setSelectionRange(position, position);
  }

  function handleKeydown(event: KeyboardEvent) {
    // IME composition owns Enter and Tab until it ends.
    if (!picker || !matches.length || event.ctrlKey || event.metaKey || event.altKey || event.isComposing || event.keyCode === 229) return;
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      const step = event.key === 'ArrowDown' ? 1 : -1;
      picker = { ...picker, active: (picker.active + step + matches.length) % matches.length };
    } else if (event.key === 'Enter' || event.key === 'Tab') {
      if (event.shiftKey) return;
      event.preventDefault();
      choose(matches[Math.min(picker.active, matches.length - 1)]);
    } else if (event.key === 'Escape') {
      // Closes only the picker; the typed brace stays and the editor stays open.
      event.preventDefault();
      event.stopPropagation();
      close();
    }
  }
</script>

<div class="command-lines-field">
  <Textarea
    mono
    {id}
    {label}
    {rows}
    {placeholder}
    spellcheck="false"
    bind:element
    {value}
    aria-invalid={invalid ? 'true' : undefined}
    aria-describedby={describedBy}
    aria-autocomplete={options.length ? 'list' : undefined}
    aria-expanded={options.length ? Boolean(picker && matches.length) : undefined}
    aria-controls={picker && matches.length ? listId : undefined}
    aria-activedescendant={picker && matches.length ? optionId(matches[Math.min(picker.active, matches.length - 1)].name) : undefined}
    oninput={handleInput}
    onkeydown={handleKeydown}
    onblur={close}
  />
  {#if picker && matches.length}
    <!-- Options never take focus: mousedown is cancelled so the caret stays in the field. -->
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <ul id={listId} class="command-placeholder-picker" role="listbox" aria-label="Insert input" onmousedown={(event) => event.preventDefault()}>
      {#each matches as option, index (option.name)}
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <li id={optionId(option.name)} role="option" aria-selected={index === picker.active} onclick={() => choose(option)}>
          <code>{`{${option.name}}`}</code><span>{option.label}</span>
        </li>
      {/each}
    </ul>
  {/if}
</div>
