# UI kit

Tokens plus Svelte 5 runes primitives shared by every JasonShell surface.

```svelte
<script lang="ts">
  import { Button, IconButton, Input, Menu, MenuItem } from '../ui';
</script>

<Input label="Name" hint="Shown in the top bar" bind:value={name} />
<Button variant="primary" busy={saving} onclick={save}>Save</Button>
<IconButton label="Close panel" icon="close" onclick={close} />
```

## Tokens (`tokens.css`, imported by `app.css`)

| Group | Use |
| --- | --- |
| `--js-type-{caption,body,body-strong,subtitle,title,display}` | `font:` shorthand: 12/16, 13/18, 14/20, 16/22, 20/28, 28/36. `--js-text-*`, `--js-leading-*` and `--js-weight-{regular,semibold,bold}` are the parts. |
| `--js-radius-{sm,md,lg,full}` | 4 controls, 8 cards and flyouts, 12 panels. |
| `--js-space-{0-5,1,1-5,2,3,4,5,6,8}` | 4px grid with 2px and 6px half steps. |
| `--js-control-{sm,md,lg}`, `--js-target-min` | 24/28/32. Compact density lowers md/lg; nothing goes below 24. |
| `--js-duration-{press,fast,normal,slow}`, `--js-ease-{standard,decelerate,accelerate}` | Enter decelerates, exit accelerates. Reduced motion collapses every duration. |
| `--js-elevation-{1,2,3}` | Controls, menus and tooltips, panels and dialogs. |
| `--js-z-*` | Layers. |
| `--js-fg*`, `--js-surface*`, `--js-fill-*`, `--js-stroke*` | Roles over the themed `--js-color-*` palette. Use these for new code. |

Rules:

- The theme engine owns `--js-color-*`, `--js-bg-*`, `--js-shadow-*`, `--js-focus-ring`, `--js-inset-highlight` and `--js-scrollbar-*` in `app.css`. Roles only read them, so presets and custom themes keep working.
- A subtree that redefines palette tokens must also carry `data-js-theme-scope`, or its roles still resolve against `:root`.
- Raw font sizes, radii and durations belong in `tokens.css` only. `tests/designSystemGuard.test.mjs` enforces that as a ratchet (`tests/fixtures/design-system-baseline.json`). Fixed native geometry (task preview insets, gallery cards, notification strip, search capsule, bar heights, stack rows) stays literal.
- Neutral hover and press use `--js-fill-hover` and `--js-fill-pressed`. Accent fills mean selected or primary.

## Primitives

`Button`, `IconButton`, `Input`, `SearchField`, `Textarea`, `Select`, `Checkbox`, `Switch`, `Menu`/`MenuItem`/`MenuSeparator`, `Tooltip`, `Spinner`, `Skeleton`, `EmptyState`, `InlineStatus`, `PanelHeader`, `VirtualList`, `Tabs`, `AssetIcon`, and the `panelEnter` attachment.

- Rest attributes and `class` reach the native element. Handlers are event attributes (`onclick`). `bind:element` exposes it.
- Button and field styles have single-class specificity, so a surface class can adjust layout without `!important`.
- `busy` keeps focus and blocks activation; `disabled` is native.
- `IconButton` needs `label`. Its tooltip defaults to the label; pass `tooltip=""` in tiny windows.
- `Switch semantics="toggle"` keeps `aria-pressed` for surfaces that predate the kit. New code uses the default `role="switch"`.
- `Tabs`, `Switch`, `Checkbox` and `Select` are controlled when `onchange` is passed: they report the choice and show only what the parent passes back. Without `onchange` they write through `bind:`. Do not combine the two.
- `Select native` keeps the platform list box and its arrow-key behaviour.
- `Menu` owns roving focus, typeahead, Escape, outside dismissal, placement and focus return. `components/ContextMenu*` are shells over the same styles for surfaces that still own those themselves.
- `VirtualList` is staged. Process Manager rows are not a fixed height (the developer summary line is optional, the start time can wrap, groups collapse and stick), so it needs a fixed-row redesign before adoption. It needs a fixed `rowHeight`; with a role other than `list` the row snippet supplies the row role.
- Panels are persistent native windows: `{@attach panelEnter()}` plays an enter motion when one is shown. Native code owns hiding, so there is no exit motion.

Gallery: `npm run dev`, then open `http://localhost:1420/tests/browser/ui-kit/?theme=base-light&density=compact`. `?surface=<label>` mounts a production surface over mocked IPC.
