import '../../../src/app.css';
import { mount } from 'svelte';
import CalendarPanelSurface from '../../../src/components/CalendarPanelSurface.svelte';
import { installPageMockIpc } from '../support/pageMockIpc';

// Production Calendar panel behind the typed strict mock IPC; used by the a11y-semantics spec (VIS-15).
installPageMockIpc({ hide_calendar_panel: () => undefined });
mount(CalendarPanelSurface, { target: document.getElementById('app')! });
document.documentElement.dataset.ready = 'true';
