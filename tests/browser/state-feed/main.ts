import { mount } from 'svelte';
import { installPageStateFeed } from '../support/pageStateFeed';
import Host from './Host.svelte';

// Real @tauri-apps/api Channel (transformCallback + ordered { message, index } delivery) against the in-memory feed
// server; the store under test is the production one.
const { ipc, feed } = installPageStateFeed({}, { audio: { masterVolumePercent: 40 } }, { label: 'audio-panel', strict: false });
mount(Host, { target: document.getElementById('app')! });
Object.assign(window, { feed, mockIpcCalls: ipc.calls });
