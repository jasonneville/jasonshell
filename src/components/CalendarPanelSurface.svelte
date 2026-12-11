<script lang="ts">
  import './CalendarPanelSurface.css';
  import { onMount } from 'svelte';
  import AnchoredPanelCloseButton from './AnchoredPanelCloseButton.svelte';
  import {
    addCalendarMonths,
    calendarMonthModel,
    createCalendarWheelNavigationState,
    formatCalendarLongDate,
    formatCalendarTimezone,
    reduceCalendarWheelNavigation
  } from '../features/top-bar/topBarUxState';
  import { formatShellTime, getInitialShellPreferences, type ShellPreferences } from '../lib/shellPreferences';
  import { hideCalendarPanel } from '../lib/calendarPanel';
  import { handlePanelEscape } from '../lib/panelEscape';
  import { Button, IconButton, panelEnter, panelExit } from '../ui';

  const CLOCK_INTERVAL_MS = 1_000;
  // Full-date accessible names for day buttons ("Friday, May 15, 2026"); visible text stays the day number.
  const DAY_LABEL_FORMAT = new Intl.DateTimeFormat(undefined, { weekday: 'long', month: 'long', day: 'numeric', year: 'numeric' });
  // Full weekday names for the abbreviated column headers, Sunday first to match calendarMonthModel.
  const WEEKDAY_LONG_LABELS = Array.from({ length: 7 }, (_value, index) =>
    new Intl.DateTimeFormat(undefined, { weekday: 'long' }).format(new Date(2026, 0, 4 + index))
  );
  const initialNow = new Date();
  let now = $state.raw(initialNow);
  let viewDate = $state.raw(new Date(initialNow.getFullYear(), initialNow.getMonth(), 1));
  let selectedDate = $state.raw(initialNow);
  const shellPreferences: ShellPreferences = getInitialShellPreferences();
  let calendarWheelNavigationState = createCalendarWheelNavigationState();

  const calendarModel = $derived(calendarMonthModel(viewDate, { selectedDate, today: now }));
  const selectedLongDate = $derived(formatCalendarLongDate(selectedDate));
  const timezoneLabel = $derived(formatCalendarTimezone(now));
  const panelTime = $derived(formatShellTime(now, shellPreferences));

  // The webview is persistent, so the clock only ticks while the panel is visible.
  let clockTimer: number | undefined;

  function stopClock() {
    if (clockTimer !== undefined) window.clearInterval(clockTimer);
    clockTimer = undefined;
  }

  function startClock() {
    if (clockTimer !== undefined) return;
    now = new Date();
    clockTimer = window.setInterval(() => {
      now = new Date();
    }, CLOCK_INTERVAL_MS);
  }

  function syncClockToVisibility() {
    if (document.visibilityState === 'hidden') stopClock();
    else startClock();
  }

  // Svelte registers `onwheel` as passive; the panel must preventDefault wheel scrolling.
  function nonPassiveWheel(node: HTMLElement) {
    node.addEventListener('wheel', handleCalendarWheel, { passive: false });
    return () => node.removeEventListener('wheel', handleCalendarWheel);
  }

  function jumpCalendarMonths(monthDelta: number) {
    viewDate = addCalendarMonths(viewDate, monthDelta);
  }

  function selectCalendarDate(date: Date) {
    selectedDate = date;
    viewDate = new Date(date.getFullYear(), date.getMonth(), 1);
  }

  function handleCalendarWheel(event: WheelEvent) {
    const result = reduceCalendarWheelNavigation(calendarWheelNavigationState, {
      deltaX: event.deltaX,
      deltaY: event.deltaY,
      deltaMode: event.deltaMode,
      timeStamp: event.timeStamp
    });
    calendarWheelNavigationState = result.state;
    if (result.preventDefault) {
      event.preventDefault();
    }
    if (result.monthDelta !== 0) {
      jumpCalendarMonths(result.monthDelta);
    }
  }

  function handleCalendarKeydown(event: KeyboardEvent) {
    handlePanelEscape(event, hideCalendarPanel);
  }

  onMount(() => {
    syncClockToVisibility();
    return stopClock;
  });
</script>

<svelte:document onvisibilitychange={syncClockToVisibility} />

<div
  id="calendar-panel"
  class="calendar-panel"
  {@attach panelEnter()}
  {@attach panelExit()}
  {@attach nonPassiveWheel}
  role="dialog"
  aria-label="Calendar and time"
  tabindex="0"
  onkeydown={handleCalendarKeydown}
>
  <header class="calendar-panel-header">
    <div>
      <strong>{panelTime}</strong>
      <span>{selectedLongDate}</span>
    </div>
    <AnchoredPanelCloseButton label="Close calendar" onClick={() => void hideCalendarPanel()} />
  </header>

  <div class="calendar-nav" aria-label="Calendar navigation">
    <IconButton class="calendar-nav-button" variant="secondary" label="Previous year" onclick={() => jumpCalendarMonths(-12)}>«</IconButton>
    <IconButton class="calendar-nav-button" variant="secondary" label="Previous month" onclick={() => jumpCalendarMonths(-1)}>‹</IconButton>
    <strong>{calendarModel.monthLabel}</strong>
    <IconButton class="calendar-nav-button" variant="secondary" label="Next month" onclick={() => jumpCalendarMonths(1)}>›</IconButton>
    <IconButton class="calendar-nav-button" variant="secondary" label="Next year" onclick={() => jumpCalendarMonths(12)}>»</IconButton>
  </div>

  <div class="calendar-grid" role="grid" aria-label={calendarModel.monthLabel}>
    <div class="calendar-grid-row" role="row">
      {#each calendarModel.weekdayLabels as weekday, index (weekday)}
        <div class="calendar-weekday" role="columnheader" aria-label={WEEKDAY_LONG_LABELS[index]}>
          <abbr title={WEEKDAY_LONG_LABELS[index]}>{weekday}</abbr>
        </div>
      {/each}
    </div>
    {#each calendarModel.weeks as week}
      <div class="calendar-grid-row" role="row">
        {#each week as day}
          <div class="calendar-grid-cell" role="gridcell">
            <Button
              variant="ghost"
              class={`calendar-day${day.inCurrentMonth ? '' : ' outside'}${day.isToday ? ' today' : ''}${day.isSelected ? ' selected' : ''}`}
              aria-label={DAY_LABEL_FORMAT.format(day.date)}
              aria-current={day.isToday ? 'date' : undefined}
              aria-pressed={day.isSelected}
              onclick={() => selectCalendarDate(day.date)}
            >
              {day.day}
            </Button>
          </div>
        {/each}
      </div>
    {/each}
  </div>

  <footer class="calendar-info">
    <span>{timezoneLabel}</span>
  </footer>
</div>

<style>
  /* Rows and cells carry grid semantics only; subgrid keeps the original 7-column layout and gaps. */
  .calendar-grid-row {
    display: grid;
    grid-column: 1 / -1;
    grid-template-columns: subgrid;
  }

  .calendar-grid-cell {
    display: grid;
    min-width: 0;
  }

  .calendar-weekday abbr {
    text-decoration: none;
  }
</style>
