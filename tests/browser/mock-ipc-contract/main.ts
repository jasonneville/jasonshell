import '../../../src/app.css';
import { mount } from 'svelte';
import CalendarPanelSurface from '../../../src/components/CalendarPanelSurface.svelte';
import { installPageMockIpc } from '../support/pageMockIpc';

// Strict mock: any IPC command other than the declared ones rejects, so the surface cannot silently call
// commands this fixture does not know about.
const ipc = installPageMockIpc({ hide_calendar_panel: () => undefined });
mount(CalendarPanelSurface, { target: document.getElementById('app')! });
Object.assign(window, { mockIpcCalls: ipc.calls });
