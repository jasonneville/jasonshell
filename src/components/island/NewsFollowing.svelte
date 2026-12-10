<script lang="ts">
  import { storiesTodayText } from '../../features/island/newsFormat';
  import { SvelteSet } from 'svelte/reactivity';
  import { MAX_CUSTOM_OUTLETS, MAX_CUSTOM_URL_CHARS, NEWS_TOPICS, NEWS_TOPIC_LABELS, type NewsTopic } from '../../features/island/newsModel';
  import { effOutlet } from '../../features/island/newsRank';
  import NewsIcon from './NewsIcon.svelte';
  import NewsSource from './NewsSource.svelte';
  import { shownOutletName, storiesTodayByOutlet, type AddOutletErrorKind, type RemoveOutletErrorKind } from './newsView';
  import type { NewsController } from './newsController.svelte';

  // NewsFollowing (plan 3.6): followed topics (pressed chips; a click unfollows), topics suggested from the reading (dashed),
  // the other topics, one row per outlet with Hide/Show (and Remove for an outlet the user added), the "Add an outlet" form
  // (plan 15, P3-B1/B2: at most five, Rust validates and fetches), and the privacy box with Pause learning and Forget my reading.
  // Every change goes through the controller (one `save_news_state` write, a toast with Undo where the plan asks for one).
  interface Props {
    controller: NewsController;
  }
  let { controller }: Props = $props();

  const news = $derived(controller.state);
  const followed = $derived(NEWS_TOPICS.filter((topic) => news.followed.includes(topic)));
  const suggested = $derived(controller.suggested.filter((topic) => !news.followed.includes(topic)));
  const more = $derived(NEWS_TOPICS.filter((topic) => !news.followed.includes(topic) && !suggested.includes(topic) && !news.muted.includes(topic)));
  const today = $derived(storiesTodayByOutlet(controller.stories, controller.now));

  const KEYS: readonly (readonly [string, string])[] = [
    ['j / k', 'Next or previous story'],
    ['m', 'Menu for the focused story'],
    ['r', 'Refresh'],
    ['[ / ]', 'Previous or next section'],
    ['Esc', 'Back, then close the panel']
  ];

  const SEP = ' · ';
  /** "4 stories today · you read this often · hidden" (the read-often mark at outlet weight 0.2 and up). */
  const sourceNote = (outletId: string, hidden: boolean, custom: boolean) =>
    [
      custom && 'Added by you',
      storiesTodayText(today.get(outletId) ?? 0),
      effOutlet(news,outletId, controller.now) >= 0.2 && 'you read this often',
      hidden && 'hidden'
    ].filter(Boolean).join(SEP);

  const toggle = (topic: NewsTopic) => (news.followed.includes(topic) ? controller.unfollow(topic) : controller.follow(topic));

  // ------------------------------------------------------------------------------------------- user-added outlets (P3-B)
  interface SourceRow {
    id: string;
    name: string;
    custom: boolean;
  }
  /**
   * One row per feed outlet, plus a saved user-added outlet the feed does not list yet (its refresh is still running).
   * A user-added outlet that is no longer saved (just removed) leaves at once, before the feed catches up.
   */
  const rows = $derived.by((): SourceRow[] => {
    const listed = new Set(controller.outlets.map((outlet) => outlet.id));
    const fromFeed = controller.outlets
      .filter((outlet) => !outlet.custom || controller.isCustomOutlet(outlet.id))
      .map((outlet) => ({ id: outlet.id, name: outlet.name, custom: outlet.custom || controller.isCustomOutlet(outlet.id) }));
    const waiting = controller.customOutlets.filter((entry) => !listed.has(entry.id)).map((entry) => ({ id: entry.id, name: shownOutletName(entry.name, entry.feedUrl), custom: true }));
    return [...fromFeed, ...waiting];
  });

  const ADD_ERRORS: Record<AddOutletErrorKind, string> = {
    invalidUrl: "That isn't a usable address. Use an https link to a news feed.",
    unreachable: "Couldn't reach that address. Check it and try again.",
    notAFeed: "That address isn't a news feed with recent stories.",
    duplicate: "You've already added that source.",
    tooMany: `You can add up to ${MAX_CUSTOM_OUTLETS} sources. Remove one to add another.`,
    shuttingDown: 'News is closing. Try again when the panel opens next.',
    busy: 'Still adding the last source. Try again in a moment.',
    failed: "Couldn't add that source. Try again."
  };
  const REMOVE_ERRORS: Record<RemoveOutletErrorKind, string> = {
    notFound: 'That source was already removed.',
    shuttingDown: 'News is closing. Try again when the panel opens next.',
    failed: "Couldn't remove that source. Try again."
  };

  const uid = $props.id();
  let address = $state('');
  let addError = $state<AddOutletErrorKind | null>(null);
  let removeError = $state('');
  let addInput: HTMLInputElement | undefined = $state();
  let sourceList: HTMLUListElement | undefined = $state();
  const removing = new SvelteSet<string>();
  const full = $derived(!controller.canAddOutlet);
  const adding = $derived(controller.addingOutlet);
  /** Where focus goes once the DOM catches up: the Add field, or the Hide button of a new row (the field is off at 5 of 5). */
  let pendingFocus = $state<{ to: 'input' } | { to: 'row'; id: string } | null>(null);

  $effect(() => {
    const target = pendingFocus;
    if (!target) return;
    if (target.to === 'input') {
      if (full || !addInput) return;
      addInput.focus();
      pendingFocus = null;
      return;
    }
    if (!rows.some((row) => row.id === target.id)) return;
    const item = Array.from(sourceList?.querySelectorAll<HTMLElement>('[data-outlet-id]') ?? []).find((element) => element.dataset.outletId === target.id);
    item?.querySelector<HTMLButtonElement>('[data-hide]')?.focus();
    pendingFocus = null;
  });

  async function addOutlet(event: SubmitEvent) {
    event.preventDefault();
    if (adding || full) return;
    removeError = '';
    const fillsList = controller.customOutlets.length + 1 >= MAX_CUSTOM_OUTLETS;
    const result = await controller.addOutlet(address);
    if (result.ok) {
      // The controller already shows the toast with Undo and announces "Added {name}. Undo available".
      address = '';
      addError = null;
      pendingFocus = fillsList ? { to: 'row', id: result.outlet.id } : { to: 'input' };
      return;
    }
    addError = result.kind;
    controller.announcement = `Couldn't add the source. ${ADD_ERRORS[result.kind]}`;
    addInput?.focus();
  }

  async function removeOutlet(row: SourceRow) {
    if (removing.has(row.id)) return;
    removing.add(row.id);
    removeError = '';
    try {
      const result = await controller.removeOutlet(row.id);
      if (result.ok) {
        // The row leaves the list: focus moves to the Add field (there is room again). The toast carries Undo.
        addError = null;
        pendingFocus = { to: 'input' };
        return;
      }
      removeError = `${row.name}: ${REMOVE_ERRORS[result.kind]}`;
      controller.announcement = removeError;
    } finally {
      removing.delete(row.id);
    }
  }
</script>

{#snippet chip(topic: NewsTopic, suggest = false)}
  {@const on = news.followed.includes(topic)}
  <button type="button" class={['news-tchip', suggest && 'is-suggest']} aria-pressed={on} onclick={() => toggle(topic)}>
    <NewsIcon name={on ? 'check' : 'plus'} size={12} />{NEWS_TOPIC_LABELS[topic]}
  </button>
{/snippet}

<div class="news-following" data-testid="news-following">
  <h3 class="news-plain">Topics you follow</h3>
  <div class="news-chips" role="group" aria-label="Topics you follow">
    {#each followed as topic (topic)}{@render chip(topic)}{:else}<p class="news-note">None yet. Followed topics get a boost in For you.</p>{/each}
  </div>

  {#if suggested.length}
    <h3 class="news-plain">Suggested from your reading</h3>
    <div class="news-chips" role="group" aria-label="Suggested from your reading">
      {#each suggested as topic (topic)}{@render chip(topic, true)}{/each}
    </div>
  {/if}

  {#if more.length}
    <h3 class="news-plain">More topics</h3>
    <div class="news-chips" role="group" aria-label="More topics">
      {#each more as topic (topic)}{@render chip(topic)}{/each}
    </div>
  {/if}

  <h3 class="news-plain">Sources</h3>
  <ul class="news-sources" aria-label="Sources" bind:this={sourceList}>
    {#each rows as outlet (outlet.id)}
      {@const hidden = news.hiddenOutlets.includes(outlet.id)}
      {@const failed = controller.failedOutlets.includes(outlet.id)}
      <li class={['news-srcrow', hidden && 'is-off']} data-testid="news-source-row" data-outlet-id={outlet.id} data-custom={outlet.custom ? 'true' : undefined}>
        <NewsSource {controller} outletId={outlet.id} name={outlet.name} size={24} showName={false} />
        <span class="news-srcname">
          <span>{outlet.name}</span>
          <small>
            {sourceNote(outlet.id, hidden, outlet.custom)}{#if failed}{SEP}<span class="news-failed">Couldn't update</span>{/if}
          </small>
        </span>
        <span class="news-srcacts">
          <button
            type="button"
            class="news-pb"
            data-hide
            aria-label={`${hidden ? 'Show' : 'Hide'} stories from ${outlet.name}`}
            onclick={() => (hidden ? controller.showOutlet(outlet.id) : controller.hideOutlet(outlet.id))}
          >{hidden ? 'Show' : 'Hide'}</button>
          {#if outlet.custom}
            <button
              type="button"
              class="news-pb"
              aria-label={`Remove ${outlet.name}`}
              aria-busy={removing.has(outlet.id) ? 'true' : undefined}
              disabled={removing.has(outlet.id)}
              onclick={() => removeOutlet(outlet)}
            >Remove</button>
          {/if}
        </span>
      </li>
    {/each}
  </ul>
  {#if removeError}<p class="news-add-error" data-testid="news-remove-error">{removeError}</p>{/if}

  <form class="news-add" aria-labelledby={`${uid}-add-title`} novalidate onsubmit={addOutlet} data-testid="news-add-outlet">
    <h4 class="news-add-title" id={`${uid}-add-title`}>Add an outlet</h4>
    <label class="news-add-label" for={`${uid}-add-url`}>Feed address</label>
    <div class="news-add-row">
      <input
        id={`${uid}-add-url`}
        class="news-add-input"
        type="url"
        inputmode="url"
        autocomplete="off"
        spellcheck="false"
        placeholder="Paste an https link to a news feed"
        maxlength={MAX_CUSTOM_URL_CHARS}
        bind:value={address}
        bind:this={addInput}
        readonly={adding}
        disabled={full}
        aria-invalid={addError ? 'true' : undefined}
        aria-describedby={[addError && `${uid}-add-error`, `${uid}-add-note`].filter(Boolean).join(' ')}
        oninput={() => (addError = null)}
      />
      <button
        type="submit"
        class="news-pb is-primary"
        disabled={adding || full}
        aria-busy={adding ? 'true' : undefined}
        aria-describedby={full ? `${uid}-add-note` : undefined}
      >{adding ? 'Adding…' : 'Add'}</button>
    </div>
    {#if addError}<p class="news-add-error" id={`${uid}-add-error`} data-testid="news-add-error">{ADD_ERRORS[addError]}</p>{/if}
    <p class="news-note news-add-note" id={`${uid}-add-note`} data-testid="news-add-note">
      {#if full}<span>You've added {MAX_CUSTOM_OUTLETS} of {MAX_CUSTOM_OUTLETS} sources. Remove one to add another.</span>{/if}
      Sources you add are fetched only from their own site and shown only in this panel.
    </p>
  </form>

  <h3 class="news-plain">Keyboard</h3>
  <ul class="news-keys" aria-label="Keyboard shortcuts" data-testid="news-keyboard">
    {#each KEYS as [keys, what] (what)}
      <li><kbd>{keys}</kbd><span>{what}</span></li>
    {/each}
  </ul>

  <div class="news-priv">
    <p>For you learns from what you open and read on this PC. It fades over about two weeks and never leaves this PC.</p>
    <div class="news-priv-row">
      <button type="button" class="news-pb" aria-pressed={!news.learning} onclick={() => controller.setLearning(!news.learning)}>
        {#if !news.learning}<NewsIcon name="check" size={12} />{/if}Pause learning
      </button>
      <button type="button" class="news-pb" onclick={() => controller.forget()}>Forget my reading</button>
    </div>
    {#if !news.learning}<p class="news-note">Learning is paused. For you keeps what it already knows.</p>{/if}
  </div>
</div>

<style>
  .news-following {
    padding-bottom: var(--js-space-2);
    position: relative;
  }

  .news-plain {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    font-weight: var(--js-weight-semibold);
    letter-spacing: 0.06em;
    margin: 18px 0 var(--js-space-0-5);
    text-transform: uppercase;
  }

  .news-plain:first-child {
    margin-top: var(--js-space-1);
  }

  .news-chips {
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-1-5);
    margin: var(--js-space-2) 0 var(--js-space-1);
  }

  .news-tchip,
  .news-pb {
    align-items: center;
    background: var(--js-fill-control);
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-full);
    color: var(--js-fg);
    cursor: pointer;
    display: inline-flex;
    flex: 0 0 auto;
    font: var(--js-type-caption);
    gap: 5px;
    height: var(--js-control-md);
    padding: 0 var(--js-space-3);
  }

  .news-tchip:hover,
  .news-pb:hover {
    background: var(--js-fill-hover);
    color: var(--js-fg-strong);
  }

  .news-tchip[aria-pressed='true'],
  .news-pb[aria-pressed='true'] {
    background: var(--js-fill-selected);
    border-color: var(--js-stroke-accent);
    color: var(--js-fg-strong);
  }

  .news-tchip.is-suggest {
    border-style: dashed;
    border-color: var(--js-stroke);
  }

  .news-tchip:focus-visible,
  .news-pb:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 1px;
  }

  .news-note {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
    margin: var(--js-space-1-5) 0;
  }

  .news-sources {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .news-srcrow {
    align-items: center;
    border-top: 1px solid var(--js-stroke-soft);
    display: flex;
    gap: 10px;
    padding: var(--js-space-2) 0;
  }

  .news-srcrow:first-child {
    border-top: 0;
  }

  .news-srcname {
    display: grid;
    flex: 1 1 auto;
    font: var(--js-type-body);
    min-width: 0;
  }

  .news-srcname small {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
  }

  .news-failed {
    color: var(--js-fg-danger);
  }

  .is-off .news-srcname,
  .is-off :global(.news-fav) {
    opacity: 0.45;
  }

  .news-srcacts {
    display: flex;
    flex: 0 0 auto;
    flex-wrap: wrap;
    gap: var(--js-space-1-5);
    justify-content: flex-end;
  }

  .news-pb:disabled {
    cursor: default;
    opacity: 0.5;
  }

  .news-pb:disabled:hover {
    background: var(--js-fill-control);
    color: var(--js-fg);
  }

  .news-pb.is-primary {
    background: var(--js-fill-accent);
    border-color: transparent;
    color: var(--js-fg-on-accent);
    font-weight: var(--js-weight-semibold);
  }

  .news-pb.is-primary:hover:not(:disabled) {
    background: var(--js-fill-accent-hover);
    color: var(--js-fg-on-accent);
  }

  .news-pb.is-primary:disabled:hover {
    background: var(--js-fill-accent);
    color: var(--js-fg-on-accent);
  }

  /* Off at 5 of 5 (not busy): a plain control, so it does not read as the next step. */
  .news-pb.is-primary:disabled:not([aria-busy='true']),
  .news-pb.is-primary:disabled:not([aria-busy='true']):hover {
    background: var(--js-fill-control);
    border-color: var(--js-stroke-soft);
    color: var(--js-fg-muted);
  }

  .news-add {
    border-top: 1px solid var(--js-stroke-soft);
    margin-top: var(--js-space-1);
    padding-top: var(--js-space-3);
  }

  .news-add-title {
    color: var(--js-fg-strong);
    font: var(--js-type-body);
    font-weight: var(--js-weight-semibold);
    margin: 0 0 var(--js-space-1);
  }

  .news-add-label {
    color: var(--js-fg-muted);
    display: block;
    font: var(--js-type-caption);
    margin-bottom: var(--js-space-1);
  }

  .news-add-row {
    align-items: center;
    display: flex;
    gap: var(--js-space-2);
  }

  .news-add-input {
    background: var(--js-surface-sunken);
    border: 1px solid var(--js-stroke);
    border-radius: var(--js-radius-sm);
    color: var(--js-fg);
    flex: 1 1 auto;
    font: var(--js-type-body);
    min-height: var(--js-control-md);
    min-width: 0;
    padding: 0 var(--js-space-2);
  }

  .news-add-input::placeholder {
    color: var(--js-fg-subtle);
  }

  .news-add-input:hover:not(:disabled),
  .news-add-input:focus {
    border-color: var(--js-stroke-accent);
  }

  .news-add-input:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 1px;
  }

  .news-add-input[aria-invalid='true'] {
    border-color: var(--js-stroke-danger);
  }

  .news-add-input:disabled {
    cursor: not-allowed;
    opacity: 0.5;
  }

  .news-add-input[readonly] {
    color: var(--js-fg-muted);
  }

  .news-add-error {
    color: var(--js-fg-danger);
    font: var(--js-type-caption);
    margin: var(--js-space-1-5) 0 0;
  }

  .news-add-note {
    margin-bottom: 0;
  }

  .news-keys {
    color: var(--js-fg);
    font: var(--js-type-caption);
    list-style: none;
    margin: var(--js-space-1) 0 0;
    padding: 0;
  }

  .news-keys li {
    align-items: center;
    display: flex;
    gap: var(--js-space-3);
    padding: var(--js-space-1) 0;
  }

  .news-keys kbd {
    background: var(--js-fill-control);
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-sm);
    color: var(--js-fg-strong);
    flex: 0 0 64px;
    font: inherit;
    padding: 1px var(--js-space-1-5);
    text-align: center;
  }

  .news-priv {
    background: var(--js-fill-control);
    border-radius: var(--js-radius-lg);
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    margin: 18px 0 var(--js-space-1);
    padding: var(--js-space-3);
  }

  .news-priv p {
    margin: 0;
  }

  .news-priv .news-note {
    margin-top: var(--js-space-2);
  }

  .news-priv-row {
    display: flex;
    flex-wrap: wrap;
    gap: var(--js-space-2);
    margin-top: 10px;
  }

  @media (forced-colors: active) {
    .news-tchip,
    .news-pb,
    .news-priv {
      border: 1px solid CanvasText;
    }

    .news-tchip[aria-pressed='true'],
    .news-pb[aria-pressed='true'] {
      forced-color-adjust: none;
      background: Highlight;
      color: HighlightText;
    }

    .is-off .news-srcname {
      color: GrayText;
    }

    .news-pb.is-primary {
      forced-color-adjust: none;
      background: Highlight;
      color: HighlightText;
    }

    .news-pb:disabled,
    .news-pb.is-primary:disabled {
      forced-color-adjust: auto;
      background: Canvas;
      border-color: GrayText;
      color: GrayText;
      opacity: 1;
    }

    .news-add-input {
      border-color: CanvasText;
    }

    .news-add-input:disabled {
      border-color: GrayText;
      color: GrayText;
      opacity: 1;
    }
  }
</style>
