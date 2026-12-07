<script lang="ts">
  import type { Snippet } from 'svelte';
  import { Tooltip } from 'melt/builders';

  type Handler<E> = (event: E) => void;

  interface Props {
    ariaHaspopup?: 'dialog' | 'menu' | 'listbox' | 'tree' | 'grid' | true | false;
    ariaLabel?: string;
    ariaSort?: 'none' | 'ascending' | 'descending' | 'other';
    ariaColindex?: number;
    ariaCurrent?: 'page' | 'step' | 'location' | 'date' | 'time' | true | false;
    ariaSelected?: boolean | 'true' | 'false';
    ariaPressed?: boolean | 'true' | 'false' | 'mixed';
    ariaDisabled?: boolean | 'true' | 'false';
    ariaBusy?: boolean | 'true' | 'false';
    ariaControls?: string;
    ariaExpanded?: boolean | 'true' | 'false';
    /** Extra description ids; merged with the tooltip's own description when one is shown. */
    ariaDescribedby?: string;
    /** `data-*` attributes by suffix, e.g. `{ 'other-desktop': 'true' }`; undefined values are omitted. */
    data?: Record<string, string | undefined>;
    dataPath?: string;
    disabled?: boolean;
    draggable?: boolean | 'true' | 'false';
    name?: string;
    role?: string;
    style?: string;
    title?: string;
    tooltip?: string;
    /** Keep `ariaLabel` for assistive tech only: no hover tooltip (the task preview is the tooltip). */
    noTooltip?: boolean;
    tabindex?: number;
    type?: 'button' | 'submit' | 'reset';
    value?: string | number;
    onClick?: Handler<MouseEvent>;
    onAuxClick?: Handler<MouseEvent>;
    onFocus?: Handler<FocusEvent>;
    onBlur?: Handler<FocusEvent>;
    onContextMenu?: Handler<MouseEvent>;
    onDblClick?: Handler<MouseEvent>;
    onDragEnd?: Handler<DragEvent>;
    onDragOver?: Handler<DragEvent>;
    onDragStart?: Handler<DragEvent>;
    onDrop?: Handler<DragEvent>;
    onKeyDown?: Handler<KeyboardEvent>;
    onMouseDown?: Handler<MouseEvent>;
    onMouseEnter?: Handler<MouseEvent>;
    onMouseLeave?: Handler<MouseEvent>;
    onPointerCancel?: Handler<PointerEvent>;
    onPointerDown?: Handler<PointerEvent>;
    onPointerEnter?: Handler<PointerEvent>;
    onPointerLeave?: Handler<PointerEvent>;
    onPointerMove?: Handler<PointerEvent>;
    onPointerUp?: Handler<PointerEvent>;
    onLostPointerCapture?: Handler<PointerEvent>;
    class?: string;
    children?: Snippet;
  }

  let {
    ariaHaspopup,
    ariaLabel,
    ariaSort,
    ariaColindex,
    ariaCurrent,
    ariaSelected,
    ariaPressed,
    ariaDisabled,
    ariaBusy,
    ariaControls,
    ariaExpanded,
    ariaDescribedby,
    data,
    dataPath,
    disabled = false,
    draggable = false,
    name,
    role,
    style,
    title,
    tooltip = '',
    noTooltip = false,
    tabindex,
    type = 'button',
    value,
    onClick,
    onAuxClick,
    onFocus,
    onBlur,
    onContextMenu,
    onDblClick,
    onDragEnd,
    onDragOver,
    onDragStart,
    onDrop,
    onKeyDown,
    onMouseDown,
    onMouseEnter,
    onMouseLeave,
    onPointerCancel,
    onPointerDown,
    onPointerEnter,
    onPointerLeave,
    onPointerMove,
    onPointerUp,
    onLostPointerCapture,
    class: className = '',
    children
  }: Props = $props();

  const actionTooltip = new Tooltip({
    closeOnPointerDown: true,
    openDelay: 500,
    closeDelay: 40,
    floatingConfig: {
      computePosition: {
        placement: 'bottom'
      }
    }
  });

  const tooltipText = $derived(noTooltip ? '' : tooltip || title || ariaLabel);

  // Caller pointer handlers run after the tooltip builder's own handlers on the same events.
  function after<E>(builderHandler: unknown, callerHandler: Handler<E> | undefined) {
    if (!callerHandler) return builderHandler as Handler<E> | undefined;
    return (event: E) => {
      if (typeof builderHandler === 'function') builderHandler(event);
      callerHandler(event);
    };
  }

  const triggerAttrs = $derived.by(() => {
    const builder: Record<PropertyKey, unknown> = tooltipText ? { ...actionTooltip.trigger } : {};
    const describedBy = [builder['aria-describedby'], ariaDescribedby].filter(Boolean).join(' ') || undefined;
    const dataAttrs = Object.fromEntries(Object.entries(data ?? {}).map(([key, value]) => [`data-${key}`, value]));
    return {
      ...dataAttrs,
      ...builder,
      'aria-describedby': describedBy,
      onfocus: after<FocusEvent>(builder.onfocus, onFocus),
      onblur: after<FocusEvent>(builder.onblur, onBlur),
      onpointerdown: after<PointerEvent>(builder.onpointerdown, onPointerDown),
      onpointerenter: after<PointerEvent>(builder.onpointerenter, onPointerEnter),
      onpointerleave: after<PointerEvent>(builder.onpointerleave, onPointerLeave),
      onpointermove: after<PointerEvent>(builder.onpointermove, onPointerMove)
    };
  });
</script>

<button
  {...triggerAttrs}
  class={className}
  type={type}
  role={role}
  aria-haspopup={ariaHaspopup}
  aria-label={ariaLabel}
  aria-sort={ariaSort}
  aria-colindex={ariaColindex}
  aria-current={ariaCurrent}
  aria-selected={ariaSelected}
  aria-pressed={ariaPressed}
  aria-disabled={ariaDisabled}
  aria-busy={ariaBusy}
  aria-controls={ariaControls}
  aria-expanded={ariaExpanded}
  title={title}
  data-path={dataPath}
  disabled={disabled}
  draggable={draggable}
  name={name}
  style={style}
  value={value}
  tabindex={tabindex}
  onclick={onClick}
  onauxclick={onAuxClick}
  oncontextmenu={onContextMenu}
  ondblclick={onDblClick}
  ondragstart={onDragStart}
  ondragend={onDragEnd}
  ondragover={onDragOver}
  ondrop={onDrop}
  onkeydown={onKeyDown}
  onmousedown={onMouseDown}
  onmouseenter={onMouseEnter}
  onmouseleave={onMouseLeave}
  onpointercancel={onPointerCancel}
  onpointerup={onPointerUp}
  onlostpointercapture={onLostPointerCapture}
>
  {@render children?.()}
</button>

{#if tooltipText}
  <div {...actionTooltip.content} class="melt-action-button-tooltip">
    {tooltipText}
  </div>
{/if}



<style>
  .melt-action-button-tooltip {
    inset: auto;
    background: var(--js-surface-flyout);
    border: 1px solid var(--js-color-border);
    border-radius: var(--js-radius-sm);
    box-shadow: var(--js-elevation-2);
    color: var(--js-color-text);
    font-size: var(--js-text-caption);
    max-width: min(18rem, calc(100vw - 0.5rem));
    margin: 0;
    overflow: hidden;
    padding: var(--js-space-0-5) var(--js-space-1-5);
    text-overflow: ellipsis;
    white-space: nowrap;
    z-index: var(--js-z-tooltip);
  }
</style>
